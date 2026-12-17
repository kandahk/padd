Output "out/1-hero.gif"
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
Type "# find files over 1GB here, with size and path" Sleep 400ms Enter
Wait+Screen@40s /raw\.mov/
Sleep 4s
