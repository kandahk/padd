Output "out/5-followup-fix.gif"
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
Type "# list the log files here" Sleep 400ms Enter
Sleep 1s
# Wait for the prompt to come back (last line ends in "$ ").
Wait@40s /\$\s*$/
Sleep 1500ms
Type "# now only the ones older than a week" Sleep 400ms Enter
Sleep 1s
Wait@40s /\$\s*$/
Sleep 2s
Type "cat config.yml" Sleep 400ms Enter
Sleep 1500ms
Type "/fix" Sleep 400ms Enter
Wait+Screen@40s /cat config\.yaml/
Sleep 1500ms
# If /fix only types the fixed command, this Enter runs it; if it already ran, it's a blank line.
Enter
Wait+Screen@20s /port: 8080/
Sleep 3s
