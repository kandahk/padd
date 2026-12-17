Output "out/4-web.gif"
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
Type "export PATH=/Users/Shared/padd-demo/stubbin:$PATH HOME=/Users/Shared/padd-demo ZDOTDIR=/Users/Shared/padd-demo/zdot HISTFILE=/Users/Shared/padd-demo/zdot/.zsh_history && cd ~/projects && padd" Enter
Sleep 3s
Type "clear" Enter
Sleep 500ms
Show
Sleep 800ms
Type "/web" Sleep 400ms Enter
Sleep 1500ms
Type "# look up the newest bun release and install that version" Sleep 400ms Enter
Wait+Screen@60s /\[y\]es/
Sleep 3s
# Don't really install it.
Type "n"
Sleep 1500ms
Hide
Type "/web" Enter
Sleep 1s
Show
