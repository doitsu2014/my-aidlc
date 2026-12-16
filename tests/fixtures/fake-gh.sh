#!/bin/sh
# Fake `gh` for tests: logs its arguments as one line to __DIR__/gh.log, then gives canned answers.
echo "$*" >> "__DIR__/gh.log"
case "$1 $2 $3" in
  "repo view acme/a") echo '{"name":"a","defaultBranchRef":{"name":"main"},"viewerPermission":"WRITE"}' ;;
  "repo view acme/b") echo '{"name":"b","defaultBranchRef":{"name":"main"},"viewerPermission":"READ"}' ;;
  "repo view acme/c") echo "GraphQL: Could not resolve to a Repository with the name 'acme/c'. (repository)" >&2; exit 1 ;;
  "repo view acme/d") echo "not logged in to any GitHub hosts. Run gh auth login to authenticate." >&2; exit 1 ;;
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
