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
  "auth login --web")
    # Device-code sign-in (P2c D11): an optional pre-delay (P2d D10), the code lines, a delay,
    # then the exit code.
    echo $$ > "__DIR__/gh.login.pid"
    sleep "$(cat "__DIR__/gh.login.predelay" 2>/dev/null || echo 0)"
    echo "! First copy your one-time code: AB12-CD34" >&2
    echo "Open this URL to continue in your web browser: https://github.com/login/device" >&2
    sleep "$(cat "__DIR__/gh.login.delay" 2>/dev/null || echo 1)"
    code=$(cat "__DIR__/gh.login.exit" 2>/dev/null || echo 0)
    if [ "$code" = 0 ]; then echo bob > "__DIR__/gh.active"; else echo "fake: login failed" >&2; fi
    exit "$code" ;;
  "pr list --repo")
    # PR and CI (P3b R11): __DIR__/gh.pr.<owner>-<repo> when it exists, else no PR.
    if [ -f "__DIR__/gh.pr.fail" ]; then echo "fake: pr list failed" >&2; exit 1; fi
    f="__DIR__/gh.pr.$(echo "$4" | tr / -)"
    if [ -f "$f" ]; then cat "$f"; else echo '[]'; fi ;;
  "pr create --repo")
    if [ -f "__DIR__/gh.create.fail" ]; then echo "fake: pr create failed" >&2; exit 1; fi ;;
  "run view "*)
    # A failed job's log (CI at the deploy gate): __DIR__/gh.runlog when it exists, else a failure.
    if [ -f "__DIR__/gh.runlog" ]; then cat "__DIR__/gh.runlog"; else echo "fake: no run" >&2; exit 1; fi ;;
  "auth status "*)
    # The active account is __DIR__/gh.active (default alice).
    active=$(cat "__DIR__/gh.active" 2>/dev/null || echo alice)
    echo "github.com"
    for a in alice bob; do
      if [ "$a" = "$active" ]; then on=true; else on=false; fi
      [ "$a" = bob ] && echo
      echo "  ✓ Logged in to github.com account $a (keyring)"
      echo "  - Active account: $on"
      echo "  - Git operations protocol: https"
      echo "  - Token: gho_************************************"
    done
    ;;
esac
exit 0
