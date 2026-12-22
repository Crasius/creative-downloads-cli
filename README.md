# cdl

**Publish your builds, manage your creations and talk to your community, from the terminal.**

`cdl` is the command line tool of [Creative Downloads](https://creative-downloads.com). It does what
you do in the Studio, and it does it the same way on your laptop and in a CI pipeline.

![cdl shows the signed-in account, the creations and their variants](docs/demo/quickstart.gif)

- **Fast uploads.** `cdl` sends only the files that changed since the last version. An upload that
  stops continues where it stopped.
- **One small binary.** No runtime, no installer. The Linux build runs in any container image.
- **Made for pipelines.** Personal access tokens, JSON output, clear exit codes and no prompts in CI.
- **Source available.** Read the code that runs in your pipeline. No telemetry.

## Contents

- [Install](#install)
- [Sign in](#sign-in)
- [Your first version](#your-first-version)
- [What you can do](#what-you-can-do)
- [Publish from a pipeline](#publish-from-a-pipeline)
- [Tips](#tips)
- [Command overview](#command-overview)
- [Documentation](#documentation)

## Install

Download the archive for your system from the [newest release](../../releases/latest). Unpack it
and put `cdl` on your `PATH`.

| System | Archive |
|---|---|
| Linux x64 | `cdl-x86_64-unknown-linux-musl.tar.gz` |
| Linux arm64 | `cdl-aarch64-unknown-linux-musl.tar.gz` |
| Windows x64 | `cdl-x86_64-pc-windows-msvc.zip` |
| macOS (Apple silicon) | `cdl-aarch64-apple-darwin.tar.gz` |
| macOS (Intel) | `cdl-x86_64-apple-darwin.tar.gz` |

The archive names stay the same for each version. Thus the address
`https://github.com/Crasius/creative-downloads-cli/releases/latest/download/<archive>` always gives
the newest version. On Linux:

```sh
curl -fsSL https://github.com/Crasius/creative-downloads-cli/releases/latest/download/cdl-x86_64-unknown-linux-musl.tar.gz \
  | tar -xz cdl
sudo mv cdl /usr/local/bin/
cdl --version
```

On Windows, unpack the zip file and move `cdl.exe` to a folder on your `PATH`.

Each release has `SHA256SUMS` to check the archives. [docs/install.md](docs/install.md) shows the
install in a CI job, in a container image and from source.

## Sign in

```sh
cdl auth login
```

`cdl` opens your browser. Sign in with your Creative Downloads account, and the terminal continues.
On a machine without a browser, for example a server over SSH, use a code instead:

```sh
cdl auth login --device
```

`cdl` prints an address and a code. Open the address on your phone or another computer and type the
code.

`cdl auth status` shows who is signed in. Your sign-in stays in the credential store of your
operating system, never in a plain file. [docs/authentication.md](docs/authentication.md) has the
details.

## Your first version

![cdl publishes a new version of a creation](docs/demo/publish.gif)

1. Create a creation. `cdl` prints its ID and the ID of its default variant:

   ```sh
   cdl creation create "Forest Pack"
   ```

   Its default variant starts private. Only you can download it.

2. Publish a build folder. Each file in `./build` becomes part of the version:

   ```sh
   cdl publish <creation-id> ./build --notes-file CHANGELOG.md
   ```

   `--notes-file` adds release notes from a Markdown file. To see what `cdl` will upload, without a
   change, add `--dry-run`.

3. Make the default variant public when you are ready. Use the default variant ID from step 1:

   ```sh
   cdl access set <variant-id> public
   ```

4. Check the result:

   ```sh
   cdl package list <creation-id>
   ```

For the next version, run the same `cdl publish` command again. `cdl` uploads only the files that
changed. Identical files go up once. If the upload stops, for example on a network failure, run the
command again to continue it.

> Where do I find the IDs? `cdl creation list` shows your creations. `cdl variant list <creation-id>`
> shows the variants of a creation and their access levels.

## What you can do

### Keep stable and beta builds apart

A creation has one or more variants, for example `Stable` and `Beta`. Each variant serves its own
version, and you publish to each one on its own.

```sh
cdl variant create <creation-id> "Beta" --description "Early builds. Can have bugs."
cdl publish <creation-id> ./build --variant <beta-variant-id>
```

Did a version go wrong? Make the variant serve an older version again:

```sh
cdl package list <creation-id>
cdl variant rollback <variant-id> <version-id>
```

### Ship one download for each platform

Give each platform build its own folder and tag it. Each folder becomes one download. The download
page then selects the download for the system of each visitor.

```sh
cdl publish <creation-id> --variant <variant-id> \
  --depot "Game:windows:x64=./build/windows" \
  --depot "Game:linux:x64=./build/linux" \
  --depot "Game:mac=./build/mac"
```

Platforms: `windows`, `linux`, `mac`, `android`. Architectures, for Windows and Linux only: `x64`,
`x86`, `arm64`, `arm32`.

Downloads that differ only by system should share one name, as in this example. The download page
then labels them by system: `Windows (x64)`, `Linux (x64)`, `macOS`. Your downloads keep the name
you gave them, so `--shared` targets and links to earlier versions still work. If the downloads
also differ in another way, use different names, for example `Full` and `Demo`. The page then
shows `Full, Windows (x64)` and `Demo, Windows (x64)`.

Do the platform builds share files, for example assets or documents? Put these files into one
folder and publish it as a shared layer. The server puts the layer files into each download, so
each visitor still gets one complete build. You upload the shared files once and keep one copy
on your disk.

```sh
cdl publish <creation-id> --variant <variant-id> \
  --depot "Game:windows:x64=./build/windows" \
  --depot "Game:linux:x64=./build/linux" \
  --depot "Game:mac=./build/mac" \
  --shared "Assets=./build/assets" \
  --shared "Runtime:windows,linux=./build/runtime"
```

The format is `--shared "<name>[:<target>[,<target>...]]=<folder>"`:

- Without targets, the layer goes into every download.
- A target is the name of a download, in any case, or a platform. A name selects every download
  with that name. A platform selects every download of that platform.
- A target that selects no download stops the publish. A target that is a download name and also
  a platform must select the same downloads.
- A layer is not a download. It has no platform and no architecture.
- When a download and a layer have the same file path, the file of the download wins.
  `cdl publish` shows how many layer files the downloads override.
- Two layers that go into the same download cannot have the same file path.
- The server sets two limits for one version: one for the downloads and one for the layers. A
  layer does not count against the download limit. If a publish has more downloads or more layers
  than the limit, `cdl publish` stops before it reads the build folders. `--dry-run` stops in the
  same way.
- `cdl package show` shows each layer on a `Shared layer` line with the downloads that it goes into.

### Control who can download

Each variant has its own access level. `cdl variant list <creation-id>` shows the variant IDs.

| You want | Command |
|---|---|
| Only you | `cdl access set <variant-id> private` |
| Everyone with the link, listed nowhere | `cdl access set <variant-id> link-only` |
| Everyone, listed with your creations | `cdl access set <variant-id> public` |
| Only paying members | `cdl access set <variant-id> members` |
| A password on one variant | `cdl access password set <variant-id> --password-stdin` |

For members-only downloads, link your membership provider (for example Patreon) in the Studio once.
Then open a variant to members in this order ([docs/creations.md](docs/creations.md) explains each
step):

```sh
cdl access tiers list
cdl access sources set <creation-id> --source <provider:source>
cdl access tiers set <variant-id> --tier <provider:source:tier>
cdl access set <variant-id> members
```

`cdl access show <creation-id>` shows the sources of a creation and the level, password protection
and tiers of each variant.

### Tell your community about a new version

![cdl writes a community post from a Markdown file and publishes it](docs/demo/post.gif)

Write the post in Markdown. Images, galleries and link cards are Markdown too, and two marker
lines have a special function:

```markdown
Version 1.4 adds 30 new trees and a winter set.

![The winter set](shots/winter.png "Snow on every tree")

![Pines](shots/pines.png)
![Birches](shots/birches.gif)

<!-- paywall -->

Members get the source files and the bonus textures.

<!-- download -->
```

- Everyone sees the part above `<!-- paywall -->`. Members see the full post.
- `<!-- download -->` puts the download card of the linked creation at that place.
- `cdl` uploads every image. A path is relative to the Markdown file. Images on lines next to each
  other are one gallery. A web address alone in a paragraph is a link card.

```sh
cdl community list
cdl post create --community <community-id> --title "Forest Pack 1.4 is out" \
  --file notes.md --cover-file cover.png --creation <creation-id> --dry-run
cdl post create --community <community-id> --title "Forest Pack 1.4 is out" \
  --file notes.md --cover-file cover.png --creation <creation-id> --publish
```

`--dry-run` checks every image and video and shows the blocks of the post, but uploads and saves nothing.
Without `--publish`, the post stays a draft. `cdl post publish <post-id>` publishes it later.
`cdl post show <post-id> --body` prints the body as Markdown that you can edit and save again.
[docs/posts.md](docs/posts.md) shows all forms and a complete example.

### Manage your creations and communities

```sh
cdl creation show <creation-id>                       # counters and variants
cdl creation rename <creation-id> "Forest Pack II"    # a page gets the name in its draft
cdl creation plan <creation-id>                       # changes of the draft that visitors do not see yet
cdl creation publish <creation-id> --yes              # show these changes to visitors
cdl creation stats <creation-id>                      # download count and traffic per day
cdl creation image set <creation-id> cover cover.png  # header, cover or thumbnail
cdl creation storage                                  # storage used against your plan
cdl community create "Northwind Insiders" --description "News and early builds"
cdl community creation add <community-id> <creation-id>
cdl community update <community-id> --cover-file banner.png --thumbnail-file icon.png
cdl community gallery create <community-id> "Screenshots" --main shots/*.png
cdl publisher update --avatar-file me.png
cdl media upload --publisher <publisher-id> logo.png  # upload once, use /media/<asset ID>
```

## Publish from a pipeline

![cdl creates a personal access token and publishes with JSON output](docs/demo/pipeline.gif)

A pipeline cannot sign in with a browser. Give it a personal access token. The token acts as you,
but only with the scopes that you give it, and it expires on a date that you set.

1. On your own machine, create a token for the job:

   ```sh
   cdl token create --name "GitLab release job" --expires-in 180 \
     --scope creations:read --scope packages:publish --scope communities:write
   ```

   `cdl` shows the secret only once. Copy it now.

2. Store the secret as a masked CI variable with the name `CDL_TOKEN`.

3. Call `cdl` in the job:

   ```yaml
   publish:
     script:
       - cdl publish "$CDL_CREATION" --variant "$CDL_VARIANT" ./dist --notes-file CHANGELOG.md
       - cdl post create --community "$CDL_COMMUNITY" --title "Version $CI_COMMIT_TAG is out"
           --file CHANGELOG.md --creation "$CDL_CREATION" --variant "$CDL_VARIANT" --publish
   ```

In a pipeline, `cdl` never asks a question. A delete and `cdl creation publish` need `--yes`.
`-o json` prints one JSON document on stdout, and the exit code tells the cause of a failure.
[docs/ci.md](docs/ci.md) has complete GitLab CI and GitHub Actions examples.
[docs/install.md](docs/install.md) shows how a CI job installs a pinned and checked `cdl`.

## Tips

- **Help for each command.** `cdl <command> --help` shows all options. `cdl publish --help`,
  `cdl token create --help` and `cdl post create --help` also show examples.

  ![cdl shows the help of its commands](docs/demo/help.gif)

- **Short names.** `cdl c` is `cdl creation`, `cdl branch` is `cdl variant`, and `cdl release` is
  `cdl package`, the command for the versions of a creation.
- **Tab completion.** Add the script for your shell, for example in `~/.bashrc`:

  ```sh
  source <(cdl completion bash)
  ```

  Scripts exist for bash, zsh, fish, PowerShell and elvish.
- **Scripts.** `-o json` prints one JSON document on stdout. Status lines and progress go to stderr,
  so a pipe gets only the result:

  ```sh
  cdl -o json creation list | jq -r '.[].creation.publicDisplayName'
  ```

- **Quiet output.** `-q` hides the status and progress lines.
- **More than one environment.** `cdl config set` adds a profile, and `--profile <name>` selects
  it. [docs/authentication.md](docs/authentication.md#profiles) shows an example.

## Command overview

| Command | What it does |
|---|---|
| `cdl auth` | `login`, `logout`, `status`, `token` |
| `cdl token` | Personal access tokens for pipelines: `create`, `list`, `revoke` |
| `cdl config` | Connection profiles: `list`, `show`, `set`, `use`, `remove` |
| `cdl publisher` | Your publisher profile: `show`, `create`, `update`, `register` |
| `cdl creation` (`c`) | `list`, `show`, `create`, `rename`, `plan`, `publish`, `delete`, `stats`, `progress`, `image`, `storage` |
| `cdl variant` (`branch`) | `list`, `show`, `create`, `update`, `delete`, `rollback`, `public` |
| `cdl access` | Who can download: `show`, `set`, `password`, `tiers`, `sources` |
| `cdl package` (`release`) | The versions of a creation: `list`, `show`, `files`, `notes`, `delete` |
| `cdl publish` | Upload a build and publish it as the new version of a variant |
| `cdl community` | `list`, `show`, `create`, `update`, `delete`, `reorder`, `posts`, `creation`, `gallery` |
| `cdl post` | `list`, `show`, `create`, `update`, `apply`, `publish`, `unpublish`, `delete` |
| `cdl media` | `upload`: images and videos for posts, galleries, covers and avatars |
| `cdl completion` | Shell completion scripts |

## Documentation

- [Install](docs/install.md): the binaries, the GitLab CI template, container images and the build
  from source
- [Authentication](docs/authentication.md): sign-in, the credential store, personal access tokens
  and profiles
- [CI pipelines](docs/ci.md): publish and announce a new version from GitLab CI or GitHub Actions
- [Creations, variants and access](docs/creations.md): pages and shared files, the list filters,
  the page draft, access per variant and a version that waits for Publish
- [Posts in Markdown](docs/posts.md): images, galleries, link cards and the marker lines of a post
- [Exit codes](docs/exit-codes.md)

## Contribute

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) shows how to build and
test `cdl`. Send security problems as [SECURITY.md](SECURITY.md) tells you, not as a public issue.

## License

`cdl` is source available under the [Functional Source License 1.1, Apache 2.0 Future License](LICENSE)
(FSL-1.1-ALv2). You may use, change and share it for any purpose except a Competing Use: making it
available to others in a commercial product or service that substitutes for `cdl`, substitutes for
another product or service Northbyte offers with it, or offers substantially similar functionality
([the license](LICENSE) has the exact terms). Two years after each version is published, that version
is also available under the Apache License 2.0.

Copyright 2026 Timon Holzhäuser. `cdl` and Creative Downloads are published by Northbyte, the sole
proprietorship of Timon Holzhäuser. The names cdl, Creative Downloads and Northbyte and their logos
are not licensed for your own products. The libraries `cdl` contains are listed with their licenses
in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
