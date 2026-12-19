# Terminal recordings

The project README shows these recordings as GIFs.

| Name | What it shows |
|---|---|
| `quickstart` | `cdl auth status`, `cdl creation list` and `cdl variant list` |
| `publish` | `cdl publish` of a build folder to the beta variant, then `cdl package list` |
| `post` | A Markdown release note with an image, `cdl post create --publish` (it uploads the image), then `cdl post list` |
| `pipeline` | `cdl token create`, then the `cdl -o json publish` command of a pipeline job, at a terminal |
| `help` | `cdl --help` and the top of `cdl publish --help` |

The `pipeline` recording runs at a terminal, so it shows the progress bar. A pipeline job has no
terminal, so it gets no progress bar. The upload speed in `publish` and `pipeline` is simulated:
the demo gateway holds each chunk for a set time before it answers.

## Render the recordings again

You need Docker. Run this command from the root of the repository:

```sh
sh docs/demo/render.sh
```

The script writes `docs/demo/<name>.gif` for every recording. To render some recordings only,
give their names, for example `sh docs/demo/render.sh publish help`.

## How it works

- The recordings use no real environment and no real token. A demo gateway gives made-up data on
  the loopback address of the container. Its source is `crates/cdl/examples/demo_server`.
- `render.sh` builds a static Linux `cdl` and the demo gateway in the cargo-zigbuild image. It
  builds them in two cargo runs, so the dependencies of the demo gateway do not change `cdl`.
- `render.sh` then runs [VHS](https://github.com/charmbracelet/vhs) in its Docker image. VHS
  types the commands of each `<name>.tape` file into a terminal and records the screen.
- The demo gateway writes a `demo_server: unserved` line for each request that it refuses.
  `render.sh` fails when a recording causes such a line, and it prints the log of the server.
- `settings.tape` holds the size, the font and the colors of all recordings. Change them there.
- `project/` holds the release notes that the recordings show and the image of the post.
- Both image versions have a digest in `render.sh`. A new image version is a change of its own.

The Docker volume `cdl-demo-cache` keeps the toolchain and the build output between two runs. To
start again from a clean state, remove the volume:

```sh
docker volume rm cdl-demo-cache
```
