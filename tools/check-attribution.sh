#!/bin/sh
# Fails when text on stdin credits an AI tool: as an author, a co-author or "Generated with ...".
# A squash merge turns a commit's other authors into co-authors on main, so authors count too.
# Usage: git log --format='author: %an <%ae>%n%B' <range> | check-attribution.sh <what>

ai='claude|anthropic|copilot|chatgpt|openai|codex|cursor|gemini|devin'
found=$(grep -Ei \
  -e "^[[:space:]]*(author|co-authored-by|signed-off-by):.*($ai)" \
  -e "generated (with|by) .*($ai)" \
  -e '^[[:space:]]*claude-session:')
if [ -n "$found" ]; then
  echo "$1 credits an AI tool; remove these lines (or commit again under your own name):" >&2
  printf '%s\n' "$found" | sed 's/^/  /' >&2
  exit 1
fi
