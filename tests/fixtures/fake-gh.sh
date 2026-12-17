#!/bin/sh
# Fake `gh` for tests: logs its arguments as one line to __DIR__/gh.log, then gives canned answers.
echo "$*" >> "__DIR__/gh.log"
# Which auth each call saw, never the token value (P2c D11).
echo "GH_TOKEN-set:$([ -n "$GH_TOKEN" ] && echo yes || echo no) GH_CONFIG_DIR:$GH_CONFIG_DIR" >> "__DIR__/gh.env.log"
case "$1 $2 $3" in
  "repo view acme/a") echo '{"name":"a","defaultBranchRef":{"name":"main"},"viewerPermission":"WRITE"}' ;;
  "repo view acme/b") echo '{"name":"b","defaultBranchRef":{"name":"main"},"viewerPermission":"READ"}' ;;
  "repo view acme/c") echo "GraphQL: Could not resolve to a Repository with the name 'acme/c'. (repository)" >&2; exit 1 ;;
  "repo view acme/d") echo "not logged in to any GitHub hosts. Run gh auth login to authenticate." >&2; exit 1 ;;
  "api user -i")
    if [ -n "$GH_TOKEN" ] && [ "$GH_TOKEN" = "$(cat "__DIR__/gh.token" 2>/dev/null)" ]; then
      echo "HTTP/2.0 200 OK"
      echo "Content-Type: application/json; charset=utf-8"
      [ -f "__DIR__/gh.expiry" ] && echo "Github-Authentication-Token-Expiration: $(cat "__DIR__/gh.expiry")"
      echo
      echo '{"login":"botuser"}'
    else
      echo "gh: Bad credentials (HTTP 401)" >&2
      exit 1
    fi ;;
  "auth status "*)
    cat <<'EOF'
github.com
  ✓ Logged in to github.com account alice (keyring)
  - Active account: true
  - Git operations protocol: https
  - Token: gho_************************************

  ✓ Logged in to github.com account bob (keyring)
  - Active account: false
  - Git operations protocol: https
  - Token: gho_************************************
EOF
    ;;
esac
exit 0
