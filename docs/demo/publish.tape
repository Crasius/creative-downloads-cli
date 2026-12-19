# Publish a build folder as the next version of the beta variant, then list the versions.
Output docs/demo/publish.gif

Source docs/demo/settings.tape

Hide
Type "cd /tmp/lantern-keep && clear"
Enter
Show

Sleep 500ms
Type "cdl publish "
Type@10ms "3b9d2c71-5e4a-4f86-a1c3-7d20e9b6f415"
Type ` ./build \`
Enter
Type "    --variant "
Type@10ms "6e2b8f40-d1c9-4a37-b05e-8f3d1c6a9b27"
Type " --notes-file CHANGELOG.md"
Sleep 300ms
Enter
Wait@60s
Sleep 4s

Type "cdl package list "
Type@10ms "3b9d2c71-5e4a-4f86-a1c3-7d20e9b6f415"
Sleep 300ms
Enter
Wait
Sleep 4s
