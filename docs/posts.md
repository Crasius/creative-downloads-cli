# Posts in Markdown

`cdl post create --file` and `cdl post update --file` read the body of a post from a Markdown
file. `cdl post apply` reads a Markdown file with front matter and creates or changes the post,
for a pipeline that runs again and again. `cdl community update --about-file` and
`cdl publisher update --about-file` read an about page in the same way. This page shows the
Markdown that `cdl` understands, including images, galleries, videos, link cards, paywall zones
and download cards.

## Contents

- [A complete example](#a-complete-example)
- [Posts from a pipeline](#posts-from-a-pipeline)
- [Post settings](#post-settings)
- [Text](#text)
- [Marker lines of a post](#marker-lines-of-a-post)
- [Images](#images)
- [Galleries](#galleries)
- [Videos](#videos)
- [Link cards](#link-cards)
- [Covers, thumbnails and avatars](#covers-thumbnails-and-avatars)
- [Check before you save](#check-before-you-save)
- [Edit a post that is online](#edit-a-post-that-is-online)
- [A body in the editor format](#a-body-in-the-editor-format)
- [Unused uploads](#unused-uploads)
- [Limits](#limits)

## A complete example

The folder `devlog-12/` holds the Markdown file and its images:

```text
devlog-12/
  devlog-12.md
  cover.png
  shots/boss.png
  shots/night.png
  shots/fire.gif
  shots/map.png
  clips/boss.mp4
```

`devlog-12.md`:

```markdown
# Devlog 12: the Flooded Crypt

The new boss waits at the end of the crypt. ![The boss in phase two](shots/boss.png "Phase two of the fight") It has two phases.

![The crypt at night](shots/night.png)
![Torches that burn](shots/fire.gif)

<!-- video clips/boss.mp4 "The first phase of the fight" -->

The trailer is online:

https://www.youtube.com/watch?v=aqz-KE-bpKQ

<!-- embed https://example.com/patch-notes "Full patch notes" -->

<!-- paywall -->

## For Insiders

The map of the crypt, for members only:

![The map of the Flooded Crypt](shots/map.png)

<!-- download -->
```

This command uploads the images, the video and the cover, then creates the draft:

```sh
cdl post create --community <community-id> --title "Devlog 12" \
  --file devlog-12/devlog-12.md --cover-file devlog-12/cover.png --creation <creation-id>
```

The post then has these blocks, from top to bottom:

1. The heading.
2. The paragraph "The new boss waits at the end of the crypt."
3. An image with the caption "Phase two of the fight".
4. The paragraph "It has two phases."
5. A gallery with two images. The GIF stays animated.
6. A video with a player and the caption "The first phase of the fight".
7. The paragraph "The trailer is online:" and a link card for the YouTube video.
8. A link card with the title "Full patch notes".
9. The paywall. Members see everything below it.
10. The heading, the paragraph and the map image.
11. The download card of the creation.

## Posts from a pipeline

`cdl post apply <file>` reads a post file: YAML front matter between two `---` lines, then the
Markdown body. The first run creates the post. A later run with the same `key` finds the post
and changes it. This release post goes with a `cdl publish` in the same job:

```markdown
---
key: release-1.4.0
community: 2b1c0000-0000-0000-0000-000000000000
title: Version 1.4.0 is out
excerpt: Faster loading and a new boss
access: members
tiers: [Builder, Studio]
tags: [release]
collection: Release notes
cover: shots/cover.png
package: last
publish: true
mail: true
---
# Version 1.4.0

![The new boss](shots/boss.png "Phase two")

Everyone can read this part.

<!-- paywall tiers="Builder, Studio" -->

The notes for Builder and Studio members.

<!-- paywall tiers="Studio" -->

The notes for Studio members only.

<!-- download package="last" -->
```

```sh
cdl -o json publish "$CDL_CREATION" --variant "$CDL_VARIANT" ./dist > publish.json
cdl -o json post apply release.md --publish-result publish.json
```

| Field | Value | Option of `cdl post create` |
|---|---|---|
| `key` | Required. Your key of the post: 1 to 100 characters of `a-z`, `0-9`, `-`, `_` and `.`, unique among the posts of the community | `--key` |
| `community` | Required. The community ID (`cdl community list`) | `--community` |
| `title` | Required. At most 256 characters | `--title` |
| `excerpt` | The teaser text of post cards, at most 512 characters. `""` clears it | `--excerpt` |
| `access` | `public` or `members` | `--public`, `--members-only` |
| `tiers` | The tiers that a members-only post requires, any one of them, by title or ID. `[]` lets any member read | `--tier`, `--no-tiers` |
| `tags` | At most 10 tags of at most 32 characters. `[]` removes them | `--tag`, `--no-tags` |
| `collection` | A collection of the community, by title or ID. `""` takes the post out | `--collection`, `--no-collection` |
| `cover` | An image file (relative to the post file) or `/media/<asset ID>`. `""` removes the cover | `--cover-file`, `--cover`, `--no-cover` |
| `creation`, `variant`, `package` | The linked creation, an ID or `last`. `package: last` also takes the creation and the variant of the publish result | `--creation`, `--variant`, `--package` |
| `publish` | `true` makes the post public (see below) | `--publish` |
| `schedule` | An RFC 3339 time, for example `2026-12-24T18:00:00Z`. The server publishes the post then. Not with `publish: true` | `--schedule`, `--no-schedule` |
| `mail` | Whether the first publish mails the post to the community. A new post mails | `--mail`, `--no-mail` |
| `comments` | Whether readers can comment. A new post takes comments | `--comments`, `--no-comments` |
| `promote` | Whether the community page promotes the post | `--promote`, `--no-promote` |

A field that the front matter leaves out keeps its value on the server, so a change in the
Studio stays until the file names the field. `cdl` refuses an unknown field and names it.

What a run does:

- It reads the community and finds the post by `key`. Without a post, it creates one with the key.
- It saves the post only when the save changes something.
- It does not upload a file again that the post holds already. The server keeps no content hash,
  so `cdl` reads each stored medium of the post with the same length as a local file and compares
  the SHA-256 of the bytes. A file that matches uses the stored medium.
- With `publish: true`, it publishes a post that is not public. A public post is published again
  only when the run changed it. Without `publish: true`, a change to a public post stays in its
  draft, and `cdl` warns.
- A `schedule` on a post that is public already is left out.

A second run with the same file therefore creates no draft, uploads nothing and saves nothing.
With `-o json`, the result is:

```json
{
  "action": "created",
  "id": "7f3e0000-0000-0000-0000-000000000000",
  "key": "release-1.4.0",
  "slug": "version-1-4-0-is-out",
  "state": "published",
  "url": "https://creative-downloads.com/creators/me/c/keep/posts/version-1-4-0-is-out",
  "uploaded": 2,
  "reused": 0
}
```

`action` is `created`, `updated` or `unchanged`. `state` is `draft`, `scheduled` or
`published`. `url` is `null` until the post is public, and when the profile names no web app
(`cdl config set --web-url`).

`--dry-run` reads the post, the tiers and the collection and checks everything. It prints the
plan and changes nothing: `action` (`create`, `update` or `unchanged`), `publish` (`now`, `again`,
`scheduled` or `no`), the files to upload, the files that the post holds already, and the blocks
of a changed body.

### The publish result

`cdl -o json publish` prints its result as one JSON document (`docs/ci.md`). Keep it in a file
and give the file to the post with `--publish-result <file>` or the environment variable
`CDL_PUBLISH_RESULT`. `last` in the front matter and `package="last"` in a download line then
mean the version of that publish. When the version is not live yet (state `uploaded`), `cdl`
refuses `last`, because a post can link only the live version.

## Post settings

`cdl post create` and `cdl post update` take every field of a post as an option; the table in
[Posts from a pipeline](#posts-from-a-pipeline) names them. `cdl post update` changes only the
options that you give. Tier and collection names resolve against the community of the post.

```sh
cdl post update 7f3e... --members-only --tier Studio --tag devlog --collection "Devlogs" \
  --schedule 2026-12-24T18:00:00Z --no-mail
```

## Text

The body is CommonMark: headings, paragraphs, **bold**, *italic*, `code`, links, lists, quotes,
code blocks and horizontal rules. Headings deeper than `###` become `###`. Tables,
strikethrough and raw HTML stay as plain text.

## Marker lines of a post

Each marker is a line of its own. It must not be in a list or a quote. Only a post body accepts
the markers.

| Line | What it does |
|---|---|
| `<!-- paywall -->` | Everyone sees the part above the line. Members see the zone below it, up to the next paywall line. |
| `<!-- paywall tiers="Builder, Studio" -->` | The same, but only members of these tiers see the zone. A tier is a tier title (in any case) or a tier ID. |
| `<!-- download -->` | Puts the download card of the linked creation (`--creation`) at this place. |
| `<!-- download package="last" -->` | Puts the card of the version of the [publish result](#the-publish-result) at this place. |

A body can have more than one paywall line. Each line starts a zone. A tier that the community
does not offer stops the command with exit code 2, and the message lists the tiers of the
community. When the post requires tiers (`--tier`, `tiers:`), a paywall line can name only those
tiers.

With `--creation` and no download marker, the card goes to the end of the body.
`--no-download-card` leaves out the card.

## Images

```markdown
![Alt text](shots/boss.png "Caption")
```

- The alt text describes the image for screen readers. The caption shows below the image. Both
  are optional.
- A relative path starts at the folder of the Markdown file. With `--stdin`, it starts at the
  working folder.
- `cdl` uploads each file once. Two images with the same content also upload once.
- An image inside a paragraph becomes a block of its own. The text before the image and the text
  after the image become two paragraphs. The order stays as in the file.
- `![Alt text](/media/<asset ID>)` uses an image that is uploaded already, for example with
  `cdl media upload`.
- An image must not be in a heading or in a link. Put it on a line of its own.
- An image on a list item stays in the list item.
- An image on another server (`https://...`) is refused. Download the file and give its local
  path, or upload it with `cdl media upload`.

## Galleries

Two or more images on lines next to each other, with no blank line between them, are one
gallery:

```markdown
![The crypt at night](shots/night.png)
![Torches that burn](shots/fire.gif)
```

A gallery has no captions. `cdl` refuses a caption in a gallery and names the line. To show a
caption, put a blank line between the images. Each image then is a block of its own.

The galleries of a community page are a different thing. `cdl community gallery` manages them;
see `cdl community gallery --help`.

## Videos

A video is a comment line of its own, because Markdown has no syntax for a video:

```markdown
<!-- video clips/boss.mp4 "Caption" -->
```

- The file is an MP4 or a WebM video of up to 90 MiB. The reader shows it with a player.
- The caption is optional. It goes in double quotes. Write `\"` for a quote inside it.
- The path follows the rules of image paths. It must not contain a space.
- `<!-- video /media/<asset ID> -->` uses a video that is uploaded already.
- A video can be in a list item or a quote, but not inside a paragraph.
- `cdl` refuses a video in an image (`![...](clip.mp4)`) and an image in a video line, and names
  the line. Covers, thumbnails, avatars and galleries take images only.

## Link cards

A paragraph that holds only a web address is a link card:

```markdown
https://www.youtube.com/watch?v=aqz-KE-bpKQ
```

A marker line gives the card a title:

```markdown
<!-- embed https://example.com/patch-notes "Full patch notes" -->
```

The reader shows the card with the host name of the address. It does not play the video of a
link. To show a video with a player, upload the file as a [video](#videos).

To show a web address as plain text, write it inside a sentence, or escape the colon:
`https\://example.com`.

## Covers, thumbnails and avatars

Each image option uploads the file and sets the image in the same command. A `--no-...` option
removes the image.

| Command | Options |
|---|---|
| `cdl post create`, `cdl post update` | `--cover-file <FILE>`, `--cover <asset ID>`, `--no-cover` |
| `cdl community update` | `--thumbnail-file <FILE>`, `--no-thumbnail`, `--cover-file <FILE>`, `--no-cover` |
| `cdl publisher update` | `--avatar-file <FILE>`, `--no-avatar`, `--cover-file <FILE>`, `--no-cover` |

## Check before you save

`cdl` reads and checks every file before the first upload. It also converts the whole body
before the first upload. When a file is bad, `cdl` lists every bad file with its line and changes
nothing:

```text
error: 2 media files cannot be uploaded; nothing was changed:
  devlog-12/devlog-12.md line 3: cannot read devlog-12/shots/boss.png: ... (os error 2)
  devlog-12/devlog-12.md line 6: devlog-12/shots/fire.gif: the GIF file has 27262976 bytes; the
  limit is 26214400 bytes (25 MiB). Make the image smaller or export it as WebP or JPEG
```

When a line of the body is bad, for example an image in a heading, `cdl` names the file and the
line and changes nothing.

`--dry-run` does the same checks and then stops. It prints the planned uploads and the blocks of
the body. It uploads nothing and saves nothing. `cdl post`, `cdl community update` and
`cdl publisher update` accept `--dry-run`.

When an upload fails, for example because the storage of your plan is full, `cdl` stops before
it saves. The post or the page keeps its old content.

## Edit a post that is online

`cdl post show <post-id> --body` prints the body as Markdown. Images, galleries, videos and link
cards use the forms on this page, also the ones that the web editor added. Images and videos use
their `/media/<asset ID>` address, so nothing uploads again:

```sh
cdl post show <post-id> --body > post.md
# Edit post.md.
cdl post update <post-id> --file post.md
```

Two shapes change on the way back. A gallery with one image comes back as a single image. A
link card without an `http` or `https` address, which the reader does not show, comes back as a
comment.

## A body in the editor format

`--body-json <file>` on `cdl post create`, `cdl post update` and `cdl post apply` sends a body
that is a rich-text JSON document, the format of the Studio editor. Use it for a block that
Markdown cannot write, for example a spec sheet. `cdl` checks the document against the schema
that it knows (version 2): the node and mark types, the top-level blocks of a post, the media
IDs, the paywall tiers and the size limits. The server checks it again. Media in the document
must be uploaded already (`cdl media upload`). With `cdl post apply`, the post file then holds
only the front matter.

## Unused uploads

The server deletes an upload that no post, community or profile uses after 7 days. An image
that a save removes from a post is deleted after 24 hours. `cdl post`, `cdl community` and
`cdl publisher` upload and save in one command, so their uploads are in use at once. When the
save fails after the upload, `cdl` tells you that the uploads stay unused.

Use `cdl media upload` only when you need the asset ID, for example for a post body that you
write by hand. Use the ID within 7 days. A post, community or profile keeps only media that its
publisher holds, so upload with `--publisher <publisher ID>` (the ID that `cdl publisher show`
prints). The other commands upload in the name of the right publisher by themselves.

## Limits

- Types: PNG, JPEG, WebP, GIF (animated GIFs stay animated) and AVIF images, and MP4 and WebM
  videos. `cdl` checks the type by the first bytes of the file, not by the file name.
- Size: 25 MiB for each image and 90 MiB for each video. The server is behind a proxy that
  refuses a request above 100 MB, so a larger video needs a lower bitrate or a shorter cut. Your
  plan can have a lower limit and a storage quota. When the server refuses a file for the plan,
  `cdl` exits with code 7 and shows the limit.
