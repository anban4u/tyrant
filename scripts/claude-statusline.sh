#!/bin/bash
# Claude Code status-line wrapper for Tyrant.
#
#   claude-statusline.sh [ORIGINAL_STATUS_LINE_COMMAND [ARGS...]]
#
# Copies the status-line event to Tyrant's quota sink, then hands it to the
# original status line, which stays in charge of the display. Tyrant keeps only
# window names, remaining percentages and reset times. With no arguments the
# original is ~/.claude/statusline-command.sh, if it exists.
payload=$(cat)
tyrant="$HOME/.tyrant/bin/tyrant"
if [[ -x "$tyrant" && "$payload" == *'"rate_limits"'* ]]; then
  printf '%s' "$payload" | "$tyrant" claude-usage >/dev/null 2>&1 || :
fi
if (($#)); then
  printf '%s' "$payload" | "$@"
elif [[ -f "$HOME/.claude/statusline-command.sh" ]]; then
  printf '%s' "$payload" | bash "$HOME/.claude/statusline-command.sh"
fi
