#!/usr/bin/env bash
set -euo pipefail

image=${1:?请指定服务端镜像}
# 与 compose.yaml 相同的运行限制。只挂载本次测试创建的匿名卷。
limits=(--init --read-only --tmpfs '/tmp:mode=1777,size=32m' --cap-drop ALL --security-opt no-new-privileges:true)
create() {
  docker create "${limits[@]}" -v /data -p 127.0.0.1::8787 "$image"
}
start() {
  docker start "$1" >/dev/null
  base="http://$(docker port "$1" 8787/tcp)"
  # 端口已映射、应用尚未监听时，Docker 也可能重置连接。
  local health
  health=$(curl -fs --retry 12 --retry-all-errors --retry-delay 1 --max-time 3 "$base/healthz") || {
    printf '服务未就绪：%s/healthz\n' "$base" >&2
    return 1
  }
  [[ $health == ok ]]
}

# 空卷也能通过健康检查，因此要在重启前核对数据库和站点身份。
snapshot() {
  docker run --rm "${limits[@]}" --volumes-from "$1:ro" --entrypoint tar "$image" \
    -C /data -cf - server.sqlite3 site-signing.key push.key | cksum
}

restored=
original=$(create)
trap 'docker rm -fv "$original" ${restored:+"$restored"} >/dev/null' EXIT
[[ $(docker inspect --format '{{.Config.User}}' "$original") == 10001:10001 ]]
start "$original"
for file in web/dist/index.html web/dist/sw.js web/dist/assets/*.wasm; do
  curl -fsS "$base/${file#web/dist/}" | cmp - "$file"
done

docker stop "$original" >/dev/null
restored=$(create)
docker run --rm "${limits[@]}" --volumes-from "$original:ro" --entrypoint tar "$image" -C /data -cf - . |
  docker run --rm -i "${limits[@]}" --volumes-from "$restored" --entrypoint tar "$image" -C /data --no-same-owner -xf -
before=$(snapshot "$original")
after=$(snapshot "$restored")
[[ $before == "$after" ]]
start "$restored"
