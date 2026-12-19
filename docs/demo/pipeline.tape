# Create a token for a pipeline, then run the publish command of a pipeline job, with JSON on stdout.
# The tape runs it at a terminal, so the progress bar shows. A pipeline job gets no progress bar.
Output docs/demo/pipeline.gif

Source docs/demo/settings.tape

Hide
Type "cd /tmp/lantern-keep && clear"
Enter
Show

Sleep 500ms
Type `cdl token create --name "GitLab release job" --scope creations:read --scope packages:publish`
Sleep 300ms
Enter
Wait
Sleep 4s

# The job gets the secret as the masked CI variable CDL_TOKEN, and the target as two variables.
Hide
Type "export CDL_TOKEN=cdl_pat_DEMOk7Qm2xVb9RtL4wNp8ZcHs3Fd6YgJa1Ue5"
Enter
Type "export CDL_CREATION=3b9d2c71-5e4a-4f86-a1c3-7d20e9b6f415 CDL_VARIANT=6e2b8f40-d1c9-4a37-b05e-8f3d1c6a9b27"
Enter
Type "clear"
Enter
Show

Sleep 500ms
Type "# The release job gets CDL_TOKEN (the secret), CDL_CREATION and CDL_VARIANT as CI variables."
Enter
Type `cdl -o json publish "$CDL_CREATION" ./build --variant "$CDL_VARIANT" --notes-file CHANGELOG.md`
Sleep 300ms
Enter
Wait@60s
Sleep 5s
