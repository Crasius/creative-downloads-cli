# Changelog

All notable changes to this project are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Exit codes and the JSON output are public API.
0.9.0 is the first public release; the entries before it describe versions that were not published publicly.

## [Unreleased]

## [0.10.0] - 2026-12-22

### Changed
- **Breaking:** the access level `link-only` replaces `signed-in` in `cdl access set`, and the JSON
  output writes `linkOnly`. Anyone with the link can download without a sign-in, and Creative
  Downloads lists the download nowhere. This needs the Creative Downloads server with the level
  `linkOnly` (`docs/creations.md`).

## [0.9.0] - 2026-12-19

`cdl` is now source available. Its code is public on GitHub, where releases for Linux, Windows and
macOS are published and pull requests are welcome.

### Changed
- `cdl` is licensed under the Functional Source License 1.1, Apache 2.0 Future License
  (FSL-1.1-ALv2) (`LICENSE`). Contributions need the contributor license agreement
  (`CLA.md`).
- The install docs download `cdl` from the GitHub releases (`docs/install.md`, `docs/ci.md`).

### Added
- Every release archive carries `THIRD-PARTY-NOTICES.txt`, the licenses of the libraries in `cdl`.

## [0.8.0] - 2026-12-18

This version needs the Creative Downloads server with the page draft (`/creations/{id}/page-draft`)
for `cdl creation rename` on a page, `cdl creation plan` and `cdl creation publish`. The other
commands work against the current server.

### Added
- `cdl creation plan <creation>` shows the changes of the page draft that visitors do not see yet:
  each card field with its live value and its draft value, and each part of the page as `added`,
  `removed` or `changed`. It shows `No pending changes.` when the draft is the same as the live
  page. `-o json` prints `creationId`, `revision`, `hasDraft`, `pending`, `head` and `parts`
  (`docs/creations.md`).
- `cdl creation publish <creation> --yes` shows the same plan and publishes the draft that it
  read. Without `--yes`, it writes the plan to stderr and stops with exit code 2. A draft that
  changed after the read stops it with exit code 6.

### Changed
- `cdl creation rename` on a page writes the name into the page draft, as the Studio does. Visitors
  see the name after `cdl creation publish`. A shared file gets the name at once. `-o json` adds
  `draft`.

### Fixed
- `cdl publish` stops with exit code 6 and the reason `page-not-ready` when the server does not
  make the version live because the page draft fails the publish rules (for example an image
  without alt text). It cancels the plan. Before, it ended with exit code 0 and the state
  `uploaded`, so a pipeline reported success while nothing went live. Fix the page in the page
  editor, then publish again. This needs the server that reports `pageNotReady` on the drafts.

## [0.7.1] - 2026-12-08

### Fixed
- `cdl auth login --device` and `--no-browser` work again against an identity provider whose
  client requires PKCE, such as the one of Creative Downloads. The device request now sends a
  PKCE challenge (S256), and the token request sends its verifier. Before, the sign-in failed
  with "Missing parameter: code_challenge_method".

## [0.7.0] - 2026-12-07

This version needs the Creative Downloads server with post keys (`key` in the post DTOs, the post
lookup by key, the community tiers read) for `cdl post apply` and `--key`. The other commands work
against the current server.

### Added
- `cdl post apply <file>` creates or changes the post of a Markdown file with YAML front matter.
  It finds the post by its `key` in the community, so a pipeline that runs again changes the same
  post. A run that changes nothing saves nothing, and a media file that the post holds already
  does not upload again. `--dry-run` prints the plan. `-o json` prints `action`, `id`, `key`,
  `slug`, `state`, `url`, `uploaded` and `reused` (`docs/posts.md`).
- `cdl post create` and `cdl post update` set every field of a post: `--key`, `--tier` and
  `--no-tiers`, `--tag` and `--no-tags`, `--collection` and `--no-collection`, `--schedule` and
  `--no-schedule`, `--mail` and `--no-mail`, `--comments` and `--no-comments`.
- `--body-json <file>` on `cdl post create`, `update` and `apply` sends a body in the editor
  format. `cdl` checks it against schema version 2 first.
- Paywall zones: a body can have more than one `<!-- paywall -->` line, and
  `<!-- paywall tiers="Builder, Studio" -->` opens a zone only for those tiers. An unknown tier
  stops with exit code 2 and lists the tiers of the community. `cdl post show --body` writes the
  tiers of a zone as tier IDs, which convert back.
- `<!-- download package="last" -->` and `package: last` use the version of the `cdl publish`
  result file (`--publish-result` or `CDL_PUBLISH_RESULT`).
- `cdl -o json publish` prints `creationId`.
- `cdl post show` shows the key, tiers, tags, collection, comments, mail and schedule of a post.

### Fixed
- `cdl post update` reset the tiers, tags, collection, comments, mail and schedule of a post to
  the defaults of the server, because its save did not send them. The save now sends every field
  of the post and keeps what the command line does not change.

### Security
- `serde_json` 1.0.157 fixes RUSTSEC-2026-0649 (a `RawValue` from a map skipped the JSON check)
  and RUSTSEC-2026-0650 (a deeply nested `Value` could overflow the stack).

## [0.6.1] - 2026-11-28

### Changed
- `cdl publish` commits the front part of a large file each time 16 more of its chunks are at
  the upload gate. Before, a file committed only after its last chunk. The server now checks
  these chunks during the upload, so the version is ready sooner after the last byte. A
  continued publish goes on at the chunk where the server stopped. The command line, the JSON
  members and the exit codes stay the same.
- The server can fail a file after one of these commits, for example when a chunk is gone. Then
  `cdl publish` names the file and the reason, commits the other files and sends that file
  again from its start. Before, any refused commit stopped the publish.
- `cdl publish --no-wait` returns only when the server holds no failed file. Before, it returned
  while a file that the server had failed blocked the version.

## [0.6.0] - 2026-11-28

This version needs the Creative Downloads server with pages, shared files and the new upload.
Production runs that server. `cdl publish` of 0.5.0 and older fails against it, because the server
removed the upload sessions and the limit of contents. Against an older server, every command that
reads a creation or a variant stops with exit code 1, and `cdl publish` stops at its first call.
Against an older server, `cdl variant delete` deletes the variant before it stops with exit code 1.
`cdl access tiers clear` removes the tiers before it stops in the same way.

### Added
- `cdl creation list --shared-files` lists your shared files. `--status live|drafts|needs-you`
  filters the list.
- `cdl creation create --kind <kind>` and `--shared-file`. `--access` sets the level of the default
  variant in the create request. `--access members` stops with exit code 2 before any request. If
  the server returns another level, the command prints the creation and stops with exit code 1.
- `cdl creation show` shows the form, the kind and cover tone or the file type, the public link,
  the access level, the live version and since when, a version that waits for Publish (and
  whether it holds the same files as the live version) and a failed upload. The public link shows only when visitors can open the creation, as the server
  answers. Otherwise the link is `-` and a status line says that visitors cannot open it.
- `cdl variant list` has the column `Access`, `cdl variant show` shows `Access` and `Live since`,
  and `cdl variant public` has the column `No sign-in`.
- [docs/creations.md](docs/creations.md).
- `cdl publish` reports the state `unchanged` when the builds hold the same files as the live
  version. The server then makes no new version. `cdl publish` cancels its draft, and `packageId`
  and `version` name the live version.
- A limit of your plan stops `cdl publish` with exit code 7 (HTTP 402). The message names the file
  or the download, the limit and the reason `max-file-size` or `storage-quota`. The row write
  checks the limits before any byte moves. `cdl publish` cancels its draft.

### Changed
- `cdl access set` takes a variant ID instead of a creation ID, because each variant has its own
  access level. An ID that is not one of your variants stops with exit code 5, and the message
  names `cdl variant list`.
- `cdl creation list` lists only your pages, last changed first.
- `cdl publish` stops with exit code 6 when a version with new files waits for Publish in the
  variant. The message names the version and tells you to publish or discard it in the Studio.
  `--cancel-running` keeps such a version. It cancels a waiting version with the same files as
  the live version.
- `cdl publish` counts only the downloads against the download limit of a version. Shared layers
  have a limit of their own. `cdl publish` reads both limits from the server. Above a limit,
  `cdl publish` and `--dry-run` stop with exit code 2 before they read the build folders. If the
  server refuses too many layers, the message names `too-many-layers` (exit code 7).
- `cdl publish` uses the new upload of the server. It opens a draft, writes one row for each
  download and shared layer, and asks which files and chunks the server holds. It sends the other
  chunks to the upload gate with a grant each, commits the files with their chunk ranges and the
  receipts of the gate, and seals the rows. A file that any version of your account holds commits
  without an upload (before: only a file of the live version). Files of up to 1 MiB share chunks.
  The command line, the JSON members and the exit codes stay the same.
- `cdl publish` hashes every file before the upload (before: only files whose size was not unique
  and files that the live version could carry over).
- An interrupted publish continues with the rows and files that the server does not hold yet. The
  record of an interrupted publish of an older `cdl` does not continue.
- `--no-wait` returns when every file is at the server and every row is sealed (before: when
  every chunk was confirmed).
- Studio links of `creation show`, `variant show` and `package show` are `/studio/<creation-id>`.
- `access set`, `variant rollback` and `variant delete` end their result line with the answer of
  the server whether visitors can open the creation.
- `access show` names each tier by the label that the server sets, then by its reference (before:
  the title of the tier, or only the reference for a tier without a title).
- `access tiers set` counts the tiers that the server stores after the write (before: the tiers
  that `cdl` sent).
- Help, labels, messages and the docs use the words of the Studio: version, not package, and
  download, not depot or build. The alias `release` and the term "release notes" stay. Command
  names, flags and the JSON member names stay the same. These labels change:
  - `package show` and `variant show`: a download is `Download` (before: `Build`). A depot with an
    unknown role is `Other` (before: `Depot`).
  - `package list`: the column `Downloads` counts the downloads of a version (before: `Builds`).
    `Downloads` in `publish` counts the same.
  - `creation list`, `creation show`, `creation stats`, `package list`, `package show`,
    `variant list` and `variant show`: the label of the download count is `Downloaded` (before:
    `Downloads`). `creation stats` writes `Last downloaded` (before: `Last download`).
  - `publish`, `variant show` and `post show`: the ID of a version is `Version ID` (before:
    `Package`).
  - The usage of `package show`, `package files`, `package notes`, `package delete` and
    `variant rollback` names the ID `<VERSION_ID>` (before: `<PACKAGE>`).
- JSON output: access levels are `private`, `signedIn`, `public` and `members` (before: `Private`,
  `SignedIn`, `Public`, `Members`). `creation list` and `creation show` drop `latestVersion`,
  `latestPublishedAt`, `fileCount`, `creation.downloadAccess` and `creation.mode`, and add
  `liveVersion`, `liveSince`, `downloadsLast30Days`, `readyVersion`, `readyVariantId`,
  `readyPlanId`, `readyChangesNothing`, `failedDownloadName`, `fileExtension`, `creation.form`,
  `creation.kind`, `creation.coverTone`, `creation.defaultVariantAccess`, `creation.accessVaries`,
  `creation.isViewableByVisitors` and `creation.lastChangedAt`. `creation show` adds `publicUrl`,
  which is `null` when visitors cannot open the creation. `creation create` renames
  `downloadAccess` to `defaultVariantAccess` and adds `form` and, for a page, `kind`. `access set`
  returns the variant ID. `access set` and `variant rollback` add `isViewableByVisitors`.
  `access show` has `downloadAccess` per variant only. `variant list`,
  `variant show` (also in `details`) and each entry of `variants` in `creation show` add
  `downloadAccess`. `variant show` adds `activatedAt`. `variant public` adds
  `allowsAnonymousDownload`. Each entry of `requiredAccessTiers` in `access show`,
  `access password`, `variant show`, `variant create` and `variant update` adds `label`.
  `access tiers set` prints the tiers that the server stores after the write, each with `label`
  (before: the tiers that `cdl` sent). In `publish`, `state` can be `unchanged`, `version` names a
  version that waits for Publish when `state` is `uploaded`, and `carriedOverBytes` counts the
  bytes that the server held from any version of your account.

### Removed
- `cdl creation advanced`.
- `cdl creation list --published` and `--access`.
- The check of `cdl publish` that the server takes shared layers. The current server always takes
  them.

### Security
- `url` 2.5.9 fixes a stack overflow in `Url::origin()` on nested `blob:` URLs
  (RUSTSEC-2026-0592).

## [0.5.0] - 2026-11-22

### Changed
- The install docs and the template download `cdl` through a stable address.

## [0.4.0] - 2026-11-22

### Fixed
- `cdl post create`, `cdl post update`, `cdl community update`, `cdl community gallery` and
  `cdl publisher update` work again with the current server. The server renamed the media fields
  (`coverBlobId` is now `coverMediaAssetId`, and so on for the thumbnail, the avatar, the gallery
  images and the media blocks of a body) and refuses the former names, so every save failed with
  HTTP 400.
- These commands upload their media in the name of the publisher of the post, community or
  profile. The server keeps media in a post, community or profile only when that publisher holds
  it.

### Added
- `cdl media upload --publisher <ID>` uploads in the name of a publisher. Without it your account
  holds the uploads.

### Changed
- The JSON output of `cdl post`, `cdl community` and `cdl publisher` names the media fields as the
  server does: `coverMediaAssetId`, `thumbnailMediaAssetId`, `avatarMediaAssetId` and, in a
  gallery, `imageMediaAssetIds`. Posts and communities also carry `publisherId`.
- `cdl publisher update` has no `--name` option. The server no longer renames a publisher through
  the API. Rename it in the browser.
- The help of `cdl publish` and the README say that downloads which differ only by system should
  share one name. The download page then labels them by system.

## [0.3.0] - 2026-10-29

### Added
- `cdl media upload <FILE>...` uploads PNG, JPEG, WebP, GIF and AVIF images of up to 25 MiB and
  MP4 and WebM videos of up to 90 MiB, and prints their asset IDs. `cdl` checks the type by the first bytes of each file. Files with the
  same content upload once. Large files show a progress bar.
- Images in the Markdown of a post body and of an about page. `![alt](path "caption")` uploads
  the file and becomes an image block. Images on lines next to each other become a gallery.
  `![alt](/media/<asset ID>)` uses an uploaded image. A web address alone in a paragraph, or
  `<!-- embed <address> "title" -->`, becomes a link card. [docs/posts.md](docs/posts.md) shows
  all forms and a complete example.
- Videos in the Markdown of a post body and of an about page.
  `<!-- video clip.mp4 "caption" -->` uploads the MP4 or WebM file and becomes a video block with a
  player. `<!-- video /media/<asset ID> -->` uses an uploaded video. `cdl post show --body` prints
  videos in the same form. Videos need a backend that stores the `video` block.
- `--dry-run` on `cdl post create`, `cdl post update`, `cdl community update` and
  `cdl publisher update` checks every file and prints the planned uploads and the blocks. It
  uploads and saves nothing.
- `cdl post create` and `cdl post update` have `--cover-file`. `cdl community update` has
  `--thumbnail-file`, `--cover-file`, `--no-thumbnail` and `--no-cover`. `cdl publisher update`
  has `--avatar-file`, `--cover-file`, `--no-avatar` and `--no-cover`.
- `cdl community gallery list|create|add|remove|reorder|set-main|delete` manages the image
  galleries of a community page. `add` and `create` take files and asset IDs. When someone saved
  the community in between, the command fails with exit code 6 and changes nothing.

### Changed
- `cdl post show --body` prints images as `![alt](/media/<asset ID> "caption")`, galleries as
  one image per line and link cards as their address. `cdl post update --file` reads these forms
  back, so images that the web editor added stay in the post. Before, the export wrote a comment
  for each image, and a save of that file removed the image.
- An image in Markdown no longer becomes its alt text. A local image uploads, and an image on
  another server stops the command with exit code 2 before any upload.
- A command that uploads files checks all files and converts the whole body before the first
  upload. A bad file stops the command, and the message names the file, the line and the limit.
- `cdl package notes --file` and `cdl publish --notes-file` refuse a local image or video in the
  release notes. Upload it with `cdl media upload` and use `/media/<asset ID>`.

## [0.2.0] - 2026-10-28

### Added
- `cdl publish --shared "<name>[:<target>[,<target>...]]=<folder>"` publishes a shared layer. The
  server puts the layer files into the downloads that the targets select: download names or
  platforms, or every download without targets. A file of the download wins over a layer file
  with the same path. Two layers with the same path in one download stop the publish before any
  upload. A server that does not support shared layers also stops the publish before any upload,
  with exit code 2.
- The JSON result of `cdl publish` and of `cdl publish --dry-run` has the new fields `layers` and
  `overriddenPaths`. The field `downloads` does not include the shared layers.
  `layers[].attachedTo` is `"every"` for a layer without targets. Otherwise it lists the downloads
  as objects with `name`, `platform` and `architecture`, so downloads with the same name stay apart.
  `overriddenPaths[].download` is an object of the same shape. `layers[].previousLayerId` is the
  layer of the previous package that the layer continues.
- `cdl package show` and `cdl variant show` show each shared layer on a `Shared layer` line with the
  downloads that it goes into. In the JSON output, each package depot has the new fields `role`
  and `attachedDepotIds`. The JSON output of `cdl variant show` has the new field `depots`: the
  depots of the package that the variant serves.

### Changed
- The `Builds` column of `cdl package list` counts only downloads, not shared layers.
- The plan declaration now includes the depot role and the attachment. A plan that an interrupted
  `cdl` 0.1.0 publish left on a variant therefore counts as another build. Run the publish again
  with `--cancel-running` to cancel that plan.

## [0.1.0] - 2026-10-26

### Added
- First version of `cdl`: sign-in, profiles, creations, variants, access, packages, publishing builds,
  communities and posts.
- `cdl token create`, `list` and `revoke` manage personal access tokens. A pipeline puts the token
  into `CDL_TOKEN`; `cdl auth status` shows when a personal access token is in use.
- Static Linux binaries (musl) for x86_64 and aarch64. A tag publishes them to the GitLab package
  registry; `templates/cdl.gitlab-ci.yml` installs them into a CI job.
- On Linux the client also trusts the Mozilla roots that it carries, so it works in images without
  a CA store.
- Every release archive has the name `cdl-<target>` without the version, and holds `cdl` at its
  root. The address `releases/latest/download/<archive>` thus always gives the newest version.
