#!/usr/bin/env bash
# Build a disposable initramfs on mini-server. Guest gets no host disks, mounts or NIC.
set -euo pipefail
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
guest_builder=$(cat <<'REMOTE'
bash -ec '
set -eu -o pipefail
cd /mnt/storage/disk1/my_cloud_gen2/tools/davtest
umask 077
scratch=$(mktemp -d "$PWD/archive-drill.XXXXXXXX")
finish() {
  result=$?
  monitor="$HOME/.local/lib/mycloud-gen2/health.py"
  if [[ -f "$monitor" ]]; then
    status=failed
    if [[ "$result" == 0 ]]; then status=passed; fi
    python3 "$monitor" --archive-drill "$status" || echo "Cannot record drill result" >&2
  fi
  python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1])" "$scratch"
  exit "$result"
}
trap finish EXIT
root="$scratch/root"
mkdir -p "$root"/{bin,sbin,usr/bin,usr/lib,lib,lib64,tmp,dev,sys,proc,etc,run}
tar -xf - -C "$root" tests/archive-guest.py tests/auth.py
cp /usr/bin/busybox "$root/bin"
ln -s busybox "$root/bin/sh"
cp -L /lib64/ld-linux-x86-64.so.2 "$root/lib64/"
release=$(readlink -f ../../current/cloud-server)
cp "$release" ../usr/bin/bindfs /usr/bin/{findmnt,fusermount3} "$root/usr/bin/"
py=$(/usr/bin/python3 -c "import sys; print(\"python%d.%d\" % sys.version_info[:2])")
cp -L /usr/bin/python3 "$root/usr/bin/$py"
ln -s "$py" "$root/usr/bin/python3"
cp -a "/usr/lib/$py" "$root/usr/lib/"
ldd "$root/usr/bin/"* "$root/usr/lib/$py/lib-dynload/"*.so |
  awk "\$2==\"=>\" && \$3~/^\\// {print \$3}" | sort -u | xargs -r cp -L -t "$root/lib"
cat > "$root/init" <<GUEST
#!/bin/sh
export PATH=/bin:/usr/bin
/bin/busybox --install -s /bin
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev
exec >/dev/console 2>&1
trap "poweroff -f" EXIT
set -eu
ip link set lo up
echo root:x:0:0:root:/root:/bin/sh >/etc/passwd
echo root:x:0: >/etc/group
echo 127.0.0.1 localhost >/etc/hosts
ln -s /proc/mounts /etc/mtab
touch /etc/fstab
python3 -B -S -u /tests/archive-guest.py
echo ARCHIVE_DRILL_OK
GUEST
chmod 700 "$root/init"
(cd "$root"; find . | cpio --quiet -o -H newc | gzip -1) > "$scratch/guest.cpio"
echo "Testing $release"
LD_LIBRARY_PATH="$PWD/usr/lib/x86_64-linux-gnu" timeout 300s usr/bin/qemu-system-x86_64 \
  -accel tcg -cpu max -m 1024 -smp 2 -no-reboot -nodefaults -display none -serial stdio -nic none \
  -L "$PWD/usr/share/qemu" -bios "$PWD/usr/share/seabios/bios-256k.bin" \
  -kernel "boot/vmlinuz-$(uname -r)" -initrd "$scratch/guest.cpio" \
  -append "console=ttyS0 mycloud_archive_drill=1 quiet panic=-1 random.trust_cpu=on" </dev/null | tee "$scratch/console"
grep -q "^ARCHIVE_DRILL_OK" "$scratch/console"
'
REMOTE
)
tar --format ustar -cf - tests/archive-guest.py tests/auth.py |
  ssh -o BatchMode=yes mini-server "$guest_builder"
