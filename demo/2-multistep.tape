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
Type "export HOME=/Users/Shared/padd-demo ZDOTDIR=/Users/Shared/padd-demo/zdot HISTFILE=/Users/Shared/padd-demo/zdot/.zsh_history && cd ~/projects && padd" Enter
Sleep 3s
Type "clear" Enter
Sleep 500ms
Show
Sleep 800ms
Type "# get the top 5 Hacker News stories, then sum up what they're about" Sleep 400ms Enter
# padd runs each step (shown as "step N:") and ends with a "padd: ..." summary.
# A step that pipes into python or runs several lines asks first (one key, no Enter).
Wait+Screen@60s /\[y\]es/
Sleep 2s
Type "y"
Wait+Screen@120s /padd: /
Sleep 5s
