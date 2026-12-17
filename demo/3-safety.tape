Output "out/3-safety.gif"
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
Type "# delete all node_modules folders here" Sleep 400ms Enter
Wait+Screen@40s /\[y\]es/
Sleep 1500ms
# Single keys, no Enter: padd reads one key at its prompt.
Type "?"
Wait+Screen@40s /\[e\]dit, \[N\]o:/
Sleep 4s
Type "n"
Sleep 2s
