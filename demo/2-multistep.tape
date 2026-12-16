Output "out/2-multistep.gif"
Require padd
Set Shell "zsh"
Set FontSize 22
Set Width 1270
Set Height 760
Set Padding 28
Set Theme "Catppuccin Mocha"
Set TypingSpeed 55ms
Set WindowBar Colorful

Hide
Type "export ZDOTDIR=$HOME/padd-demo/zdot HISTFILE=$HOME/padd-demo/zdot/.zsh_history && cd ~/padd-demo/projects && padd" Enter
Sleep 3s
Type "clear" Enter
Sleep 500ms
Show
Sleep 800ms
Type "# get the top 5 Hacker News stories with curl and show them as a numbered list" Sleep 400ms Enter
# Multi-line or risky steps ask first (single key, no Enter). If a take
# asks more than once, add another Wait + Type "y", or re-record.
Wait+Screen@60s /\[y\]es/
Sleep 1500ms
Type "y"
Wait+Screen@120s /(?m)^\s*5[.)]/
Sleep 4s
