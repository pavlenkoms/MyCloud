#!/usr/bin/env bash
set -euo pipefail
umask 077
cd "/mnt/storage/disk1/my_cloud_gen2"
mkdir -p cache/cargo cache/target releases
image=mycloud-gen2-rust:1.86-jpeg
docker build -t "$image" - < src/deploy/Dockerfile.jpeg
docker run --rm --user "$(id -u):$(id -g)" --cap-drop=ALL --security-opt=no-new-privileges \
  --memory=3g --cpus=2 --pids-limit=384 \
  -v "$PWD/src:/src:ro" -v "$PWD/cache:/cache" -w /src \
  -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target \
  "$image" bash -ec 'cargo test --features cloud-server/fast-jpeg --locked --workspace --release -j2 && cargo build --features fast-jpeg --locked --release -p cloud-server -j2'
