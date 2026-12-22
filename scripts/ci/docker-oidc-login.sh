#!/usr/bin/env bash
# Copied unchanged from microterm (scripts/ci/docker-oidc-login.sh): fix it there first.
# Authenticate Docker to Trylle Container Cloud (container.cloud) using Trylle's
# short-lived OIDC Trusted Publishing bot token (TRYLLE_BOT_TOKEN -> POST /v1/docker/token),
# with an optional static username/password fallback when running outside Trylle CI.
set -euo pipefail

REGISTRY_REF="${1:-container.cloud/trylle}"
shift || true
MODE="push"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode)
      MODE="${2:-push}"
      shift 2
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

case "$MODE" in
  push|pull) ;;
  *)
    echo "--mode must be push or pull, not ${MODE}." >&2
    exit 2
    ;;
esac

REGISTRY_HOST="${REGISTRY_REF%%/*}"
REGISTRY_NAMESPACE="${REGISTRY_REF#*/}"
if [[ "$REGISTRY_NAMESPACE" == "$REGISTRY_HOST" ]]; then
  REGISTRY_NAMESPACE=""
fi
TRYLLE_API_URL="${TRYLLE_API_URL:-https://api.trylle.com}"

EFFECTIVE_BOT_TOKEN="${CONTAINER_CLOUD_BOT_TOKEN:-${TRYLLE_BOT_TOKEN:-}}"

# Optional static credential fallback (e.g. external CI / forks).
if [[ -z "${EFFECTIVE_BOT_TOKEN}" ]]; then
  if [[ -n "${CONTAINER_CLOUD_PASSWORD:-}" ]]; then
    echo "${CONTAINER_CLOUD_PASSWORD}" | docker login "${REGISTRY_HOST}" \
      -u "${CONTAINER_CLOUD_USERNAME:-robot}" --password-stdin
    exit 0
  fi
  echo "error: neither CONTAINER_CLOUD_BOT_TOKEN, TRYLLE_BOT_TOKEN, nor CONTAINER_CLOUD_PASSWORD is set for ${REGISTRY_HOST}" >&2
  exit 1
fi

# Store ephemeral bot token in mode-0600 file inside RUNNER_TEMP and register an
# on-demand Docker credential helper so credentials refresh right at pull/push time.
state_dir="${RUNNER_TEMP:-/tmp}/trylle-docker-oidc"
mkdir -p "$state_dir"
chmod 700 "$state_dir"
(
  umask 077
  printf '%s' "$EFFECTIVE_BOT_TOKEN" > "${state_dir}/bot.token"
  cat > "${state_dir}/config.env" <<EOF
TRYLLE_API_URL=$(printf '%q' "$TRYLLE_API_URL")
REGISTRY_HOST=$(printf '%q' "$REGISTRY_HOST")
REGISTRY_NAMESPACE=$(printf '%q' "$REGISTRY_NAMESPACE")
BOT_TOKEN_FILE=$(printf '%q' "${state_dir}/bot.token")
EOF
)

helper_dir="${HOME}/.local/bin"
mkdir -p "$helper_dir"
helper_path="${helper_dir}/docker-credential-trylle-ci"
cat > "$helper_path" <<EOF
#!/usr/bin/env bash
set -euo pipefail
case "\${1:-}" in
  get)
    req_host="\$(cat)"
    source $(printf '%q' "${state_dir}/config.env")
    req_host="\${req_host#https://}"
    req_host="\${req_host#http://}"
    req_host="\${req_host%%/*}"
    if [[ "\$req_host" != "\$REGISTRY_HOST" ]]; then
      exit 1
    fi
    bot_token="\$(cat "\$BOT_TOKEN_FILE")"
    payload="{}"
    if [[ -n "\$REGISTRY_NAMESPACE" ]]; then
      payload="\$(jq -cn --arg ns "\$REGISTRY_NAMESPACE" '{namespace: \$ns}')"
    fi
    resp="\$(curl -fsS -X POST "\${TRYLLE_API_URL}/v1/docker/token" \\
      -H "Authorization: Bearer \${bot_token}" \\
      -H "Content-Type: application/json" \\
      -d "\$payload")"
    jq -cn --argjson r "\$resp" --arg url "\$REGISTRY_HOST" \\
      '{ServerURL: \$url, Username: \$r.username, Secret: \$r.token}'
    ;;
  store|erase)
    cat >/dev/null || true
    ;;
  list)
    echo '{}'
    ;;
  *)
    exit 1
    ;;
esac
EOF
chmod 700 "$helper_path"
if [[ -w /usr/local/bin ]]; then
  ln -sf "$helper_path" /usr/local/bin/docker-credential-trylle-ci
elif command -v sudo >/dev/null 2>&1; then
  sudo -n ln -sf "$helper_path" /usr/local/bin/docker-credential-trylle-ci 2>/dev/null || true
fi
if [[ -n "${GITHUB_PATH:-}" ]]; then
  echo "$helper_dir" >> "$GITHUB_PATH"
fi
export PATH="${helper_dir}:${PATH}"

mkdir -p "${HOME}/.docker"
cfg="${HOME}/.docker/config.json"
if [[ ! -s "$cfg" ]]; then
  echo '{}' > "$cfg"
fi
tmp_cfg="$(mktemp)"
jq --arg host "$REGISTRY_HOST" '
  .credHelpers = ((.credHelpers // {}) + {($host): "trylle-ci"})
  | if .auths then .auths |= del(.[$host]) else . end
' "$cfg" > "$tmp_cfg"
mv "$tmp_cfg" "$cfg"
chmod 600 "$cfg"

# Fail fast: verify token minting works before starting long builds.
cred_json="$(printf '%s' "$REGISTRY_HOST" | "$helper_path" get)"
docker_username="$(printf '%s' "$cred_json" | jq -r '.Username // empty')"
docker_password="$(printf '%s' "$cred_json" | jq -r '.Secret // empty')"
if [[ -z "$docker_username" || -z "$docker_password" ]]; then
  echo "POST /v1/docker/token did not return username and token." >&2
  exit 1
fi
echo "::add-mask::$docker_password"
echo "Configured Trylle OIDC credential helper for ${REGISTRY_HOST} (${docker_username})" >&2
