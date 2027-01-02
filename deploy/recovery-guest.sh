#!/usr/bin/env bash
# Inside disposable Ubuntu tmpfs only. No production config or credentials.
set -euo pipefail
umask 077
[[ "$PWD" == /drill && -x /drill/cloud-server ]]
server=/drill/cloud-server
mkdir source
cd source
printf 'listen="127.0.0.1:18080"\ndata="data"\ncpu=2\n' > config.toml
password=isolated-recovery-test
auth=$(printf 'admin:%s' "$password" | base64)
stop_server() {
    kill -INT "$pid"
    wait "$pid"
}
request() {
    local method=$1 route=$2 expected=$3 body=${4:-} response
    exec 3<>/dev/tcp/127.0.0.1/18080
    printf '%s /api/%s HTTP/1.1\r\nHost: localhost\r\nAuthorization: Basic %s\r\nX-Cloud: 1\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' "$method" "$route" "$auth" "${#body}" "$body" >&3
    response=$(cat <&3)
    exec 3>&-
    [[ "$response" == "HTTP/1.1 $expected "* ]]
    reply=${response#*$'\r\n\r\n'}
}
start_server() {
    "$server" >server.log 2>&1 &
    pid=$!
    for ((i=0;i<200;i++)); do
        kill -0 "$pid"
        if grep -q 'address=127.0.0.1:18080' server.log; then
            request POST login 200
            return
        fi
        sleep 0.1
    done
    exit 1
}
check_file() {
    request GET "content?path=$1" 200
    [[ "$reply" == "$2" ]]
}
export CLOUD_PASSWORD="$password"
start_server
unset CLOUD_PASSWORD
request PUT 'files?path=probe.txt' 201 original
request PUT 'files?path=probe.txt' 204 latest
request PATCH 'files?path=probe.txt' 204 '{"tags":["verified"],"favorite":true}'
request PUT 'files?path=gone.txt' 201 deleted
request DELETE 'files?path=gone.txt' 204
stop_server
"$server" backup-incremental ../seed
"$server" backup-incremental ../generation ../seed
cp config.toml ../saved.toml
sha256sum ../saved.toml > ../config.sha256

started=$SECONDS
"$server" verify-backup ../generation
sha256sum -c ../config.sha256
mkdir ../restore
cp ../saved.toml ../restore/config.toml
cp -R ../generation ../restore/data
cd ../restore
"$server" verify-backup data
grep -q files:node:deleted data/audit.jsonl
start_server
check_file probe.txt latest
request GET 'files?view=favorites&tag=verified' 200
[[ "$reply" == *probe.txt* ]]
request GET 'versions?path=probe.txt' 200
version=$(sed -nE 's/.*"id":([0-9]+).*/\1/p' <<<"$reply")
[[ "$version" =~ ^[0-9]+$ ]]
request POST "versions?path=probe.txt&id=$version" 201
check_file probe.txt original
request GET 'files?view=trash' 200
[[ "$reply" == *gone.txt* ]]
trash=$(sed -nE 's/.*"trash":([0-9]+).*/\1/p' <<<"$reply")
[[ "$trash" =~ ^[0-9]+$ ]]
request POST "restore?id=$trash" 201
check_file gone.txt deleted
stop_server
elapsed=$((SECONDS-started))

cd ../source
start_server
check_file probe.txt latest
request GET 'files?view=trash' 200
[[ "$reply" == *gone.txt* ]]
stop_server
"$server" verify-backup ../generation
echo "RECOVERY_OK $elapsed"
