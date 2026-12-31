# Exit codes

`cdl` ends with one of these codes. They are public API: scripts and pipelines may branch on them, and
a change is a breaking change (`CliError::exit_code` in `crates/cdl-core/src/error.rs` is the code).

| Code | Meaning | Typical cause |
|---|---|---|
| 0 | Success | |
| 1 | Local failure | The credential store failed, a file cannot be written, a creation image or a file of a running upload cannot be opened, the server sent an unreadable answer or another access level than `creation create --access` asks for |
| 2 | Invalid input or usage | A wrong argument, an unknown profile, an input file that is missing or not valid, a missing `--yes`, an unfinished publish of another build that this machine started on the variant (`cdl publish`; `--cancel-running` cancels it), a personal access token where the command needs your own sign-in (`cdl token`) |
| 3 | Not signed in | No stored sign-in, an expired refresh token, HTTP 401, a refused sign-in |
| 4 | Forbidden | HTTP 403: the account lacks the right, the plan lacks the feature, or the personal access token lacks the scope |
| 5 | Not found | HTTP 404: a wrong ID, or the item belongs to another account |
| 6 | Conflict | HTTP 409 or 412: the item changed meanwhile, a running operation blocks this one, a version of the variant with new files waits for Publish (`cdl publish`), the page draft of the creation fails the publish rules (`cdl publish`, reason `page-not-ready`), or another post of the community holds the post key (`cdl post`) |
| 7 | Other API refusal | Any other HTTP error, for example 400 validation errors (such as `members` access for a variant without a tier) or 5xx after the retries; HTTP 402 when a version exceeds a limit of your plan (`cdl publish`, reason `max-file-size` or `storage-quota`); also from the upload gate during a publish; a tier list of a community that a membership provider did not complete (`cdl post`) |
| 8 | Network failure | DNS, TLS or connection errors, timeouts |
| 9 | Operation failed | A long-running server operation, such as a publish, reported a failure; the server refused a file or failed it again and again; the upload gate refused fresh grants again and again; Ctrl+C stopped a publish |

With `--output json`, errors are still printed as text on stderr. stdout stays empty, except when the
command already changed something before it failed. Then stdout holds that result. For example,
`cdl creation delete` prints the creations that it deleted when a moderation case holds one of the
others.
