#!/bin/sh
# Fake `gh` for runner tests: logs its arguments as one line to __DIR__/gh.log and exits 0.
echo "$*" >> "__DIR__/gh.log"
exit 0
