# Write release notes in Markdown, post them to the community, then list the posts.
Output docs/demo/post.gif

Source docs/demo/settings.tape

Hide
Type "cd /tmp/lantern-keep && clear"
Enter
Show

Sleep 500ms
Type "cat notes.md"
Sleep 300ms
Enter
Wait
Sleep 3.5s

Type "clear"
Enter
Type "cdl post create --community "
Type@10ms "9c4e1a7b-2f5d-4b83-a6e0-d7b1c3f5e902"
Type ` \`
Enter
Type `    --title "Lantern Keep 0.9 beta is out" --file notes.md \`
Enter
Type "    --creation "
Type@10ms "3b9d2c71-5e4a-4f86-a1c3-7d20e9b6f415"
Type " --publish"
Sleep 300ms
Enter
Wait
Sleep 3s

Type "cdl post list --community "
Type@10ms "9c4e1a7b-2f5d-4b83-a6e0-d7b1c3f5e902"
Sleep 300ms
Enter
Wait
Sleep 4s
