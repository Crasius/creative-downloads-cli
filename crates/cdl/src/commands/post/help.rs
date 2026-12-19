//! The long help texts of `cdl post`. `docs/posts.md` holds the complete reference.

pub(super) const BODY_HELP: &str = "\
Body:
  The body is Markdown (CommonMark). Marker lines, each on a line of its own and not inside a list
  or a quote, place the blocks that only a post has:

    <!-- paywall -->                     everything below it is for members only, up to the next
                                         paywall line
    <!-- paywall tiers=\"Builder,Studio\" -->  the same, only for members of these tiers (a tier
                                         title or ID; the post must require them too, --tier)
    <!-- download -->                    the download card of the linked creation (--creation)
    <!-- download package=\"last\" -->     the card of the version that `cdl publish` made, read
                                         from its result file (--publish-result)

  With --creation and no download marker, the card goes to the end of the body; --no-download-card
  leaves it out.

  Images, galleries and embeds (docs/posts.md has a complete example):

    ![alt](shots/1.png \"caption\")   an image; cdl uploads the file. A path is relative to the
                                     Markdown file (to the working folder for --stdin)
    ![a](1.png)                      two or more images on lines next to each other, with no
    ![b](2.gif)                      blank line between them, are one gallery (no captions)
    ![alt](/media/<asset ID>)        an image that is uploaded already
    https://youtu.be/...             a web address alone in a paragraph is a link card;
    <!-- embed <URL> \"Title\" -->     gives the card a title

  An image inside a paragraph becomes a block of its own, in the order of the text. PNG, JPEG,
  WebP, GIF (animated too) and AVIF up to 25 MiB. Images on other servers are refused. Headings
  deeper than ### become ###. Tables, strikethrough and raw HTML stay as text.

  --body-json takes the body as a rich-text JSON document (the Studio editor format) instead.
  cdl checks it against the schema that it knows; the server checks it again.

  cdl checks every image and the whole body before the first upload, so a bad path changes
  nothing. --dry-run prints the planned uploads and the blocks and stops there.";

pub(super) const CREATE_HELP: &str = "\
Examples:
  # A draft from a Markdown file with images and a cover image:
  cdl post create --community 2b1c... --title \"Devlog 12\" --file devlog-12.md \\
    --cover-file devlog-12/cover.png

  # Check the images and show the blocks first, without uploading or saving:
  cdl post create --community 2b1c... --title \"Devlog 12\" --file devlog-12.md --dry-run

  # The automatic community post of a release pipeline, right after `cdl publish`: one command
  # creates the post, links the new version (the download card goes to the end) and publishes it.
  cdl post create --community \"$CDL_COMMUNITY\" --title \"Version $VERSION is out\" \\
    --file CHANGELOG.md --creation \"$CDL_CREATION\" --variant \"$CDL_VARIANT\" --publish

  Leave out --package to link the live version of the variant, so the card always offers the
  newest version. A --package must be the live version of the variant.

  A pipeline that runs again should not make a second post: `cdl post apply` finds the post by
  its key and changes it instead.";

pub(super) const UPDATE_HELP: &str = "\
Update loads the post, changes only the given options and saves it with the loaded version. When
someone saved the post in between, the update fails with exit code 6; run it again.

--file and --stdin replace the whole body. `cdl post show <ID> --body` prints the current body with
every image, gallery, embed and paywall in the forms above, also the ones that the web editor
added. Edit that file and save it again; nothing is lost:

  cdl post show 7f3e... --body > post.md
  cdl post update 7f3e... --file post.md

A change to a published post changes its draft; pass --publish (or run `cdl post publish`) to make
it public. --dry-run reads the post but changes nothing.";

pub(super) const APPLY_HELP: &str = "\
The file starts with YAML front matter between two --- lines; the Markdown body follows:

  ---
  key: release-1.4.0            # required: your key of the post, unique in the community
  community: 2b1c...            # required: the community ID
  title: Version 1.4.0 is out   # required
  excerpt: Faster loading       # \"\" clears it
  access: members               # public or members
  tiers: [Builder, Studio]      # members of these tiers only (titles or IDs)
  tags: [release, windows]
  collection: Release notes     # a collection title or ID; \"\" takes the post out
  cover: shots/cover.png        # a file, or /media/<asset ID>; \"\" removes the cover
  package: last                 # link the version of the publish result (also creation, variant)
  publish: true                 # or schedule: 2026-12-24T18:00:00Z
  mail: false                   # the first publish mails the post to the community
  comments: true
  promote: false
  ---

A field that the front matter leaves out keeps its value on the server. The first run creates
the post; a later run with the same key changes it. A run that changes nothing saves nothing,
and media that the post holds already is not uploaded again (cdl compares the bytes).

Examples:
  # After `cdl -o json publish ... > publish.json` in the same job:
  cdl post apply release.md --publish-result publish.json

  # Show what the run would do:
  cdl post apply release.md --publish-result publish.json --dry-run";
