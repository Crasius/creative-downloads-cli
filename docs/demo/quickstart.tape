# The first minute: show the signed-in account, list the creations, then list the variants of one.
Output docs/demo/quickstart.gif

Source docs/demo/settings.tape

Hide
Type "cd /tmp/lantern-keep && clear"
Enter
Show

Sleep 500ms
Type "cdl auth status"
Sleep 300ms
Enter
Wait
Sleep 2.5s

Type "cdl creation list"
Sleep 300ms
Enter
Wait
Sleep 3s

Type "cdl variant list "
Type@10ms "3b9d2c71-5e4a-4f86-a1c3-7d20e9b6f415"
Sleep 300ms
Enter
Wait
Sleep 4s
