#!/usr/bin/env bash
# Run with ssh mini-server 'bash -s' < tests/davfs-vm.sh
# Guest contains only a disposable synthetic data tree. No NIC, disks, KVM or host mounts.
set -euo pipefail
cd /mnt/storage/disk1/my_cloud_gen2/tools/davtest
umask 077
root=$(mktemp -d "$PWD/guest.XXXXXX")
cleanup(){
  # Only the unique disposable guest created by this invocation.
  python3 - "$root" <<'PYTHON'
from pathlib import Path
import shutil,sys
guest=Path(sys.argv[1])
assert guest.parent==Path.cwd() and guest.name.startswith("guest.")
shutil.rmtree(guest)
guest.with_suffix(guest.suffix+'.cpio').unlink(missing_ok=True)
PYTHON
}
trap cleanup EXIT
mkdir -p "$root"/{bin,sbin,usr,dev,sys,proc,lib,lib64,tmp,root,run/mount,run/mount.davfs,var/cache/davfs2,mnt,vol/files/1,etc/davfs2/certs/private}
cp /usr/bin/busybox "$root/bin"
ln -s busybox "$root/bin/sh"
cp ../../current/cloud-server "$root/bin/"
cp ../usr/sbin/mount.davfs "$root/sbin/"
cp -L /lib64/ld-linux-x86-64.so.2 "$root/lib64/"
LD_LIBRARY_PATH="$PWD/../usr/lib/x86_64-linux-gnu" ldd "$root"/{sbin/mount.davfs,bin/cloud-server} | awk '$2=="=>" && $3~/^\// {print $3}' | sort -u | xargs -r cp -L -t "$root/lib"
cat > "$root/init" <<'GUEST'
#!/bin/sh
export PATH=/bin:/sbin
/bin/busybox --install -s /bin
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev
exec >/dev/console 2>&1
trap 'poweroff -f' EXIT
set -e
ip link set lo up
echo 'root:x:0:0:root:/root:/bin/sh' >/etc/passwd
echo 'davfs2:x:777:777:davfs2:/var/cache/davfs2:/bin/false' >>/etc/passwd
echo 'root:x:0:' >/etc/group
echo 'davfs2:x:777:' >>/etc/group
echo '127.0.0.1 localhost' >/etc/hosts
ln -s /proc/mounts /etc/mtab
ln -s /run /var/run
touch /etc/fstab
chown 777:777 /var/cache/davfs2 /run/mount.davfs
chmod 755 / /bin /sbin /lib /lib64 /etc /var /var/cache /dev /mnt /run
chmod 1777 /tmp
echo 'use_locks 0' >/etc/davfs2/davfs2.conf
echo 'ask_auth 0' >>/etc/davfs2/davfs2.conf
echo '/mnt admin davfs-test-only' >/etc/davfs2/secrets
chmod 600 /etc/davfs2/secrets
echo test-content >/vol/files/1/check.txt
CLOUD_PASSWORD=davfs-test-only CLOUD_DATA=/vol cloud-server &
for i in $(seq 1 50); do test -e /vol/audit.jsonl && break; sleep 1; done
sleep 1
mount.davfs http://127.0.0.1:8080/remote.php/dav/files/admin/ /mnt -o ro
grep ' /mnt ' /proc/mounts
ls -l /mnt
test "$(cat /mnt/check.txt)" = test-content
umount /mnt
echo DAVFS_MOUNT_OK
GUEST
chmod 755 "$root/init"
(cd "$root"; find . | cpio --quiet -o -H newc | gzip -1) > "$root.cpio"
LD_LIBRARY_PATH="$PWD/usr/lib/x86_64-linux-gnu" timeout 150s usr/bin/qemu-system-x86_64 \
  -accel tcg -cpu max -m 1024 -smp 2 -no-reboot -nodefaults -display none -serial stdio -nic none \
  -L "$PWD/usr/share/qemu" -bios "$PWD/usr/share/seabios/bios-256k.bin" \
  -kernel "boot/vmlinuz-$(uname -r)" -initrd "$root.cpio" \
  -append 'console=ttyS0 quiet panic=-1 random.trust_cpu=on' </dev/null | tee "$root.log"
grep -q DAVFS_MOUNT_OK "$root.log"
