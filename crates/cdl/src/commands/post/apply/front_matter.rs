//! The post file of `cdl post apply`: YAML front matter between two `---` lines, then the Markdown
//! body. The front matter names the same fields as the options of `cdl post create`; a field that
//! it leaves out keeps the value of the post on the server.

use std::path::Path;

use serde::Deserialize;
use uuid::Uuid;

use cdl_api::creator::authoring_contract::check_key;
use cdl_api::creator::check_length;
use cdl_api::creator::post::TITLE_MAX_LENGTH;
use cdl_api::creator::rich_text::DownloadCard;
use cdl_core::{CliError, Result};

use super::super::{PostFields, parse_time};
use crate::commands::markdown::MarkdownSource;

/// The value of `creation`, `variant` and `package` that names the publish result.
const LATEST: &str = "last";

/// The front matter, as the author writes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FrontMatter {
    pub(super) key: String,
    pub(super) community: Uuid,
    pub(super) title: String,
    excerpt: Option<String>,
    access: Option<Access>,
    tiers: Option<Vec<String>>,
    tags: Option<Vec<String>>,
    collection: Option<String>,
    cover: Option<String>,
    creation: Option<String>,
    variant: Option<String>,
    package: Option<String>,
    publish: Option<bool>,
    schedule: Option<String>,
    mail: Option<bool>,
    comments: Option<bool>,
    promote: Option<bool>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Access {
    Public,
    Members,
}

/// A post file, split into its front matter and its body.
#[derive(Debug)]
pub(super) struct PostFile {
    pub(super) front: FrontMatter,
    /// The body. Its text starts with one empty line per front matter line, so the line numbers
    /// of conversion errors are the line numbers of the file.
    pub(super) body: MarkdownSource,
}

/// The link of the post to a creation, where `last` still waits for the publish result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Link {
    creation: Option<Ref>,
    variant: Option<Ref>,
    package: Option<Ref>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ref {
    Id(Uuid),
    Latest,
}

impl PostFile {
    pub(super) fn parse(text: &str, path: &Path) -> Result<Self> {
        let label = path.display().to_string();
        let located = |message: String| CliError::Input(format!("{label}: {message}"));
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let (yaml, body, front_lines) = split(text).ok_or_else(|| {
            located(
                "the file must start with front matter: a line ---, then key, community and title \
                 as YAML, then a line ---"
                    .to_owned(),
            )
        })?;
        let front: FrontMatter = serde_saphyr::from_str(yaml)
            .map_err(|error| located(format!("the front matter is not valid: {error}")))?;
        front.check().map_err(|error| match error {
            CliError::Input(message) => located(message),
            other => other,
        })?;
        let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let text = format!("{}{body}", "\n".repeat(front_lines));
        Ok(Self { front, body: MarkdownSource { text, base, label } })
    }

    /// Whether the body holds more than blank lines.
    pub(super) fn has_body(&self) -> bool {
        !self.body.text.trim().is_empty()
    }
}

/// The YAML between the two `---` lines, the rest, and the line count up to the rest.
fn split(text: &str) -> Option<(&str, &str, usize)> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let start = first.len();
    let mut end = start;
    let mut count = 1;
    for line in lines {
        count += 1;
        if line.trim_end() == "---" {
            let yaml = text.get(start..end)?;
            let body = text.get(end + line.len()..)?;
            return Some((yaml, body, count));
        }
        end += line.len();
    }
    None
}

impl FrontMatter {
    fn check(&self) -> Result<()> {
        check_key(&self.key)?;
        check_length("title", &self.title, TITLE_MAX_LENGTH)?;
        if self.title.trim().is_empty() {
            return Err(CliError::Input("the title is empty".to_owned()));
        }
        if self.publish == Some(true) && self.schedule.is_some() {
            return Err(CliError::Input(
                "publish: true and schedule exclude each other; publish now or at the time"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    /// The options that the front matter names; `base` is the folder of the post file.
    pub(super) fn to_fields(&self, base: &Path) -> Result<(PostFields, Link)> {
        let mut fields = PostFields {
            key: Some(self.key.clone()),
            excerpt: self.excerpt.clone(),
            members_only: matches!(self.access, Some(Access::Members)),
            public: matches!(self.access, Some(Access::Public)),
            publish: self.publish == Some(true),
            mail: self.mail == Some(true),
            no_mail: self.mail == Some(false),
            comments: self.comments == Some(true),
            no_comments: self.comments == Some(false),
            promote: self.promote == Some(true),
            no_promote: self.promote == Some(false),
            ..PostFields::default()
        };
        match &self.tiers {
            Some(tiers) if tiers.is_empty() => fields.no_tiers = true,
            Some(tiers) => fields.tiers.clone_from(tiers),
            None => {}
        }
        match &self.tags {
            Some(tags) if tags.is_empty() => fields.no_tags = true,
            Some(tags) => fields.tags.clone_from(tags),
            None => {}
        }
        match self.collection.as_deref().map(str::trim) {
            Some("") => fields.no_collection = true,
            Some(collection) => fields.collection = Some(collection.to_owned()),
            None => {}
        }
        if let Some(schedule) = &self.schedule {
            fields.schedule = Some(parse_time(schedule.trim()).map_err(|problem| {
                CliError::Input(format!("schedule \"{schedule}\": {problem}"))
            })?);
        }
        self.apply_cover(&mut fields, base)?;
        Ok((fields, self.link()?))
    }

    fn apply_cover(&self, fields: &mut PostFields, base: &Path) -> Result<()> {
        let Some(cover) = self.cover.as_deref().map(str::trim) else {
            return Ok(());
        };
        if cover.is_empty() {
            fields.no_cover = true;
        } else if let Some(asset) = cover.strip_prefix("/media/") {
            fields.cover = Some(Uuid::parse_str(asset).map_err(|_| {
                CliError::Input(format!("cover \"{cover}\": /media/ needs an asset ID"))
            })?);
        } else {
            fields.cover_file = Some(base.join(cover));
        }
        Ok(())
    }

    fn link(&self) -> Result<Link> {
        let parse = |name: &str, value: &Option<String>| -> Result<Option<Ref>> {
            let Some(value) = value.as_deref().map(str::trim) else {
                return Ok(None);
            };
            if value == LATEST {
                return Ok(Some(Ref::Latest));
            }
            Uuid::parse_str(value).map(|id| Some(Ref::Id(id))).map_err(|_| {
                CliError::Input(format!("{name} \"{value}\" is neither an ID nor {LATEST}"))
            })
        };
        let mut link = Link {
            creation: parse("creation", &self.creation)?,
            variant: parse("variant", &self.variant)?,
            package: parse("package", &self.package)?,
        };
        // The version of the result belongs to its creation and variant.
        if link.package == Some(Ref::Latest) {
            link.creation = link.creation.or(Some(Ref::Latest));
            link.variant = link.variant.or(Some(Ref::Latest));
        }
        Ok(link)
    }
}

impl Link {
    pub(super) fn needs_latest(&self) -> bool {
        [self.creation, self.variant, self.package].contains(&Some(Ref::Latest))
    }

    /// Writes the link into `fields`, with `latest` for each `last`.
    pub(super) fn apply(
        &self,
        fields: &mut PostFields,
        latest: Option<DownloadCard>,
    ) -> Result<()> {
        let pick = |reference: Option<Ref>, from_latest: fn(&DownloadCard) -> Option<Uuid>| {
            match reference {
                None => Ok(None),
                Some(Ref::Id(id)) => Ok(Some(id)),
                Some(Ref::Latest) => {
                    latest.as_ref().and_then(from_latest).map(Some).ok_or_else(|| {
                        CliError::Input(
                        "last needs the result file of `cdl -o json publish` (--publish-result or \
                         CDL_PUBLISH_RESULT)"
                            .to_owned(),
                    )
                    })
                }
            }
        };
        fields.creation = pick(self.creation, |card| Some(card.creation))?;
        fields.variant = pick(self.variant, |card| card.variant)?;
        fields.package = pick(self.package, |card| card.package)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use uuid::Uuid;

    use cdl_api::creator::rich_text::DownloadCard;

    use super::{PostFile, split};

    const COMMUNITY: &str = "00000000-0000-0000-0000-00000000000c";

    fn parse(front: &str, body: &str) -> cdl_core::Result<PostFile> {
        PostFile::parse(&format!("---\n{front}---\n{body}"), Path::new("posts/release.md"))
    }

    #[test]
    fn the_body_keeps_the_line_numbers_of_the_file() {
        let (yaml, body, lines) = split("---\nkey: a\n---\nline 4\n").unwrap();
        assert_eq!((yaml, body, lines), ("key: a\n", "line 4\n", 3));
        let file = parse(&format!("key: a\ncommunity: {COMMUNITY}\ntitle: T\n"), "Body\n").unwrap();
        assert_eq!(file.body.text, "\n\n\n\n\nBody\n");
        assert_eq!(file.body.base, Path::new("posts"));
    }

    #[test]
    fn every_field_maps_to_its_option() {
        let front = format!(
            "key: release-1.4.0\ncommunity: {COMMUNITY}\ntitle: Version 1.4.0\nexcerpt: \"\"\n\
             access: members\ntiers: [Builder]\ntags: []\ncollection: Release notes\n\
             cover: shots/cover.png\nschedule: 2030-01-02T03:04:05Z\nmail: false\n\
             comments: true\npromote: false\n"
        );
        let file = parse(&front, "").unwrap();
        let (fields, link) = file.front.to_fields(Path::new("posts")).unwrap();
        assert_eq!(fields.key.as_deref(), Some("release-1.4.0"));
        assert_eq!(fields.excerpt.as_deref(), Some(""));
        assert!(fields.members_only && !fields.public);
        assert_eq!(fields.tiers, ["Builder"]);
        assert!(fields.no_tags);
        assert_eq!(fields.collection.as_deref(), Some("Release notes"));
        assert_eq!(fields.cover_file.as_deref(), Some(Path::new("posts/shots/cover.png")));
        assert_eq!(fields.schedule.unwrap().unix_timestamp(), 1_893_553_445);
        assert!(fields.no_mail && fields.comments && fields.no_promote && !fields.publish);
        assert!(!link.needs_latest());
    }

    #[test]
    fn package_last_takes_creation_variant_and_package_from_the_result() {
        let front = format!("key: k\ncommunity: {COMMUNITY}\ntitle: T\npackage: last\n");
        let file = parse(&front, "").unwrap();
        let (mut fields, link) = file.front.to_fields(Path::new(".")).unwrap();
        assert!(link.needs_latest());
        assert!(link.apply(&mut fields, None).is_err(), "last without a result file");
        let latest = DownloadCard {
            creation: Uuid::from_u128(1),
            variant: Some(Uuid::from_u128(2)),
            package: Some(Uuid::from_u128(3)),
        };
        link.apply(&mut fields, Some(latest)).unwrap();
        assert_eq!(
            (fields.creation, fields.variant, fields.package),
            (Some(Uuid::from_u128(1)), Some(Uuid::from_u128(2)), Some(Uuid::from_u128(3)))
        );
    }

    #[test]
    fn a_bad_front_matter_is_a_usage_error_that_names_the_file() {
        let cases = [
            "---\nkey: k\n".to_owned(),
            "no front matter".to_owned(),
            format!("---\nkey: k\ncommunity: {COMMUNITY}\n---\n"),
            format!("---\nkey: K!\ncommunity: {COMMUNITY}\ntitle: T\n---\n"),
            format!("---\nkey: k\ncommunity: {COMMUNITY}\ntitle: T\nauthor: me\n---\n"),
            format!(
                "---\nkey: k\ncommunity: {COMMUNITY}\ntitle: T\npublish: true\nschedule: 2030-01-01T00:00:00Z\n---\n"
            ),
            format!("---\nkey: k\ncommunity: {COMMUNITY}\ntitle: T\naccess: friends\n---\n"),
        ];
        for text in cases {
            let error = PostFile::parse(&text, Path::new("release.md")).unwrap_err();
            assert_eq!(error.exit_code(), 2, "{text}");
            assert!(error.to_string().starts_with("release.md: "), "{text}: {error}");
        }
    }
}
