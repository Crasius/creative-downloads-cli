# Terminal recordings

The project README shows these recordings. Each `<name>.tape` holds the commands that
[VHS](https://github.com/charmbracelet/vhs) types, and `settings.tape` the size, the font and the
colors of all of them. A demo gateway (`crates/cdl/examples/demo_server`) answers with made-up data,
so no recording uses a real environment or a real token.

Render them again from the root of the repository. You need Docker:

```sh
sh docs/demo/render.sh                # every recording
sh docs/demo/render.sh publish help   # some of them
```

- The upload speed in `publish` and `pipeline` is simulated: the demo gateway holds each chunk for a
  set time before it answers.
- The script fails and prints the log of the demo gateway when a recording sends a request that the
  gateway does not serve. Add the call to the gateway then.
- `render.sh` pins both Docker images by digest. A new image version is a change of its own.
- The Docker volume `cdl-demo-cache` keeps the toolchain and the build output between two runs. To
  start clean, run `docker volume rm cdl-demo-cache`.
