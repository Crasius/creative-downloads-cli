# The built-in help: page through the command list, then read the top of the publish help.
Output docs/demo/help.gif

Source docs/demo/settings.tape

# Keep the colors of the help when a pipe takes the output.
Env CLICOLOR_FORCE "1"

# The help shows the value of each set variable. Without this, it shows the demo address.
Hide
Type "unset CDL_API_URL && cd /tmp/lantern-keep && clear"
Enter
Show

Sleep 500ms
Type "cdl --help | more"
Sleep 300ms
Enter
Sleep 4.5s
# The help has 65 lines, and a page has 31. The second Space shows the end, and the pager stops.
Space
Sleep 3.5s
Space
Wait
Sleep 1.5s

Type "clear"
Enter
Type "cdl publish --help | head -n 27"
Sleep 300ms
Enter
Wait
Sleep 5s
