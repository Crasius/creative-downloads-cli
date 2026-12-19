# The settings that every recording sources. render.sh starts the demo gateway before each tape.
Require cdl

Set Shell "bash"
Set FontSize 15
Set Width 1280
Set Height 720
Set Padding 20
Set Theme "Catppuccin Mocha"
Set WindowBar Colorful
Set CursorBlink false
Set TypingSpeed 45ms
Set Framerate 24

# The demo gateway on the loopback address. cdl allows plain http only to a loopback address.
Env CDL_API_URL "http://127.0.0.1:8787"
# A made-up access token of the user "northwind", with a fake signature and an example.test issuer.
# The demo gateway takes any bearer, and cdl reads the account from the token without a network call.
Env CDL_TOKEN "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJodHRwczovL2F1dGguZXhhbXBsZS50ZXN0L3JlYWxtcy9kZW1vIiwic3ViIjoiMmY3YzllMTQtNmIzYS00ZDhlLTljNTEtYTBlN2I0ZDI2ZjgzIiwicHJlZmVycmVkX3VzZXJuYW1lIjoibm9ydGh3aW5kIiwibmFtZSI6Ik5vcnRod2luZCBTdHVkaW8iLCJlbWFpbCI6ImhlbGxvQG5vcnRod2luZC5leGFtcGxlIiwicmVhbG1fYWNjZXNzIjp7InJvbGVzIjpbImNyZWF0b3IiXX19.ZGVtby1zaWduYXR1cmU"
# An empty configuration folder: no profile and no interrupted publish of the host can leak in.
Env CDL_CONFIG_DIR "/tmp/cdl-config"
