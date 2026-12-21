# Creations, variants and access

A creation has one of two forms:

- A page has a kind, a cover tone and a public page at `/s/<short ID>`.
- A shared file serves one file behind the short link `/f/<short ID>`. It has no page.

Each creation has variants. Each variant has its own access level, its own password and its own
tiers. The default variant serves a download when the visitor makes no choice.

## Contents

- [List your creations](#list-your-creations)
- [Show a creation](#show-a-creation)
- [Create a creation](#create-a-creation)
- [Change a page](#change-a-page)
- [Who can download](#who-can-download)
- [Who can see a creation](#who-can-see-a-creation)
- [Publish a new version](#publish-a-new-version)

## List your creations

`cdl creation list` lists your pages. The creation that changed last comes first. A change by you
or a new live version moves a creation to the top.

```sh
cdl creation list
cdl creation list --shared-files
cdl creation list --status needs-you --search forest
```

| Option | Effect |
|---|---|
| `--shared-files` | Lists your shared files instead of your pages. The Studio also lists them apart. |
| `--status live` | Only creations with a live version in at least one variant. |
| `--status drafts` | Only creations without a live version. |
| `--status needs-you` | Only creations that wait for you: a version to publish, a failed or paused upload, or a moderation notice. |
| `--search <text>` | Only creations whose name contains the text. |
| `--limit <n>`, `--all` | The number of rows. The default is 50. |

The table of pages shows the kind and the number of variants. The table of shared files shows the
file type instead. Both tables show these columns:

- `Access` is the level of the default variant. `(varies)` follows when the variants have
  different levels.
- `Version` is the version that the default variant serves. `(4 waits)` follows when version 4
  waits for Publish.

## Show a creation

`cdl creation show <creation-id>` shows these fields:

- The form, the kind and the cover tone of a page, or the file type of a shared file.
- The public link and the Studio link. The profile must name the web app (`cdl config set
  --web-url`). The built-in profiles name it. The public link shows `-` while visitors cannot
  open the creation ([Who can see a creation](#who-can-see-a-creation)).
- The access level of the default variant.
- The time of the last change, the live version and the time when it went live.
- A version that waits for Publish, and whether it holds the same files as the live version. A
  status line tells you to publish or discard it in the Studio.
- The counters (download count, sizes, traffic) and the variants.

`-o json` prints the server record with the members `form`, `kind`, `coverTone`,
`defaultVariantAccess`, `accessVaries`, `lastChangedAt`, `liveVersion` and `liveSince`. The
members `variants`, `publicUrl` and `studioUrl` follow the record. Each entry of `variants` has
the level of its variant in `downloadAccess`. `publicUrl` is `null` when visitors cannot open the
creation.

## Create a creation

```sh
cdl creation create "Forest Pack" --kind print-3d
cdl creation create "stems.zip" --shared-file
cdl creation create "Lantern Keep" --kind game --access public
```

- `--kind` takes `game`, `print-3d`, `model-3d`, `album`, `brush-set`, `wallpapers`,
  `sample-pack`, `print-and-play` or `other`. Without `--kind`, the page gets `other`.
- `--shared-file` creates a shared file. It has no kind, so you cannot use it with `--kind`.
- `--access` sets the level of the default variant in the create request. Without `--access`,
  the variant starts private.

`cdl creation create --access members` stops with exit code 2 before any request. A new creation
has no tier, and a `members` variant needs one. [Who can download](#who-can-download) shows the
steps.

The command prints the ID of the creation and the ID of its default variant.

The server can return another level than `--access` asks for, for example when it does not read
the level of the create request. Then the command prints the creation and stops with exit code 1.
The message names the `cdl access set` command that sets the level.

`-o json` prints `id`, `defaultVariantId`, `name`, `form`, `kind`, `defaultVariantAccess` and
`studioUrl`. A shared file has no `kind` member.

## Change a page

A page has a private draft, as in the page editor of the Studio. The changes go into the draft.
Visitors see them only after you publish the draft. A shared file has no page and no draft.

```sh
cdl creation rename <creation-id> "Forest Pack II"
cdl creation plan <creation-id>
cdl creation publish <creation-id> --yes
```

- `cdl creation rename` writes the name of a page into its draft. The result line tells you to run
  `cdl creation publish`. The name of a shared file changes at once. `-o json` prints `id`, `name`
  and `draft`. `draft` is `true` when the name went into the draft.
- `cdl creation plan` shows the changes that a publish makes:
  - Each field of the page card that is different, with the live value and the draft value:
    `publicDisplayName` (the name), `kind`, `coverTone` and `shortDescription`.
  - Each part of the page (for example the links or a gallery) by its kind and ID: `added`,
    `removed` or `changed`. A part is `changed` when its content is different. A part that only
    moved on the page is not a change. The plan does not know if a part is empty: a new empty
    part shows as `added`, and a part that became empty shows as `changed`.

  The plan shows `No pending changes.` when the draft is the same as the live page, or when the
  page has no draft.
- `cdl creation publish` shows the same plan and publishes the draft. Without `--yes`, it writes
  the plan to stderr and stops with exit code 2. When nothing is pending, it publishes nothing and
  ends with exit code 0.

`cdl creation publish` publishes the draft that it read. When the draft changes after that read,
for example in the Studio, the server refuses the publish. The command then stops with exit code 6.
Run `cdl creation plan` again to see the new changes. When the server refuses the draft, for
example because a part is not complete, the message lists the problems of the server (exit code 7).
`cdl creation plan` and `cdl creation publish` on a shared file stop with exit code 2.

`-o json` of `cdl creation plan` prints `creationId`, `revision`, `hasDraft`, `pending`, `head`
and `parts`. Each entry of `head` has `field`, `before` and `after`. Each entry of `parts` has
`id`, `kind` and `change`. `cdl creation publish` adds `published`.

`cdl creation publish` publishes the page. `cdl publish` uploads a new version of the downloads
([Publish a new version](#publish-a-new-version)).

## Who can download

Set the access level on a variant. `cdl variant list <creation-id>` shows the variant IDs and
their levels.

```sh
cdl access set <variant-id> public
cdl access show <creation-id>
```

`cdl access set` takes a variant ID, not a creation ID. An ID that is not one of your variants
stops the command with exit code 5. The message names `cdl variant list`.

| Level | Who can download |
|---|---|
| `private` | Only you. |
| `link-only` | Anyone with the link, also without a sign-in. Creative Downloads lists the download nowhere. |
| `public` | Everyone, also without a sign-in. Your creator page can list the creation. |
| `members` | Members who hold a tier that the variant names. |

The JSON output writes the levels as the server does: `private`, `linkOnly`, `public` and
`members`.

The server refuses `members` for a variant without a tier (exit code 7). It also refuses to clear
the tiers of a `members` variant. Do these steps in this sequence to open a variant to members:

1. Run `cdl access tiers list` to see the references of your sources and tiers.
2. Run `cdl access sources set <creation-id> --source <provider>:<source>`.
3. Run `cdl access tiers set <variant-id> --tier <provider>:<source>:<tier>`.
4. Run `cdl access set <variant-id> members`.

To close a `members` variant again, first set another level. Then clear its tiers.

`cdl access show` names each tier of a variant by its label and its reference, for example
`Knight (patreon:12345:678)`. The server sets the label, also for a tier without a title.
`cdl access tiers set` takes the reference.

`cdl access tiers set` prints the number of tiers that the variant stores after the write. With
`-o json`, it prints the stored tiers. Each stored tier has its label in `label`. Each entry of
`requiredAccessTiers` in the JSON of a variant also has `label`.

## Who can see a creation

Visitors can open the public link of a creation only when both conditions are true:

- A variant that is not `private` serves a live version.
- No moderation case holds the creation.

The server decides this. `cdl` shows the answer of the server:

- `cdl creation show` shows the public link only when visitors can open it. Otherwise a status
  line says that visitors cannot open the creation.
- `cdl access set`, `cdl variant rollback` and `cdl variant delete` end their result line with
  `visitors can open the creation` or `visitors cannot open the creation`.
- The JSON output of `cdl access set` and `cdl variant rollback` has the answer in
  `isViewableByVisitors`. `cdl creation list` and `cdl creation show` have it in
  `creation.isViewableByVisitors`.

A default variant without `--access` starts private. Visitors cannot open such a creation, also
after its first publish, until you set another level.

## Publish a new version

A version that `cdl publish` uploads goes live in its variant when the upload completes. When the
builds hold the same files as the live version, the server makes no new version. `cdl publish`
then cancels its draft and reports the state `unchanged` with the live version.

The Studio can keep an uploaded version back until you select Publish. While such a version waits,
the server refuses a new upload to that variant. `cdl publish` then stops with exit code 6, and the
message names the waiting version. `--cancel-running` does not discard it. Publish or discard the
version in the Studio, then run `cdl publish` again. A waiting version with the same files as the
live version changes nothing, so `--cancel-running` cancels it.

A version must fit the limits of your plan: the size of each file and the free storage. When it
does not, `cdl publish` stops before it sends a byte, or at the file that exceeds the limit. The
exit code is 7, and the message names the file or the download, the limit and the reason
(`max-file-size` or `storage-quota`). `cdl publish` cancels its draft.

A shared file holds one download with one file and no shared layer. The server refuses another
shape (exit code 7).
