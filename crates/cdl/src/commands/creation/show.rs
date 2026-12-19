//! `cdl creation show`: one creation with its form, its counters and its variants.

use serde::Serialize;
use uuid::Uuid;

use cdl_api::content::creations::{self, Creation, CreationForm, CreationSummary};
use cdl_api::content::variants::{self, VariantDetail};
use cdl_core::Result;

use super::list::access_cell;
use super::{display_name, studio_url, timestamp};
use crate::context::Context;
use crate::output::{Human, bytes, or_dash};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreationView {
    #[serde(flatten)]
    summary: CreationSummary,
    variants: Vec<VariantDetail>,
    public_url: Option<String>,
    studio_url: Option<String>,
}

pub async fn show(id: Uuid, context: &Context) -> Result<()> {
    let api = context.api();
    let summary = creations::summary(api, id).await?;
    let variants = variants::details_of_creation(api, id).await?;
    if let Some(version) = summary.ready_version {
        let same = if summary.ready_changes_nothing {
            " and holds the same files as the live version"
        } else {
            ""
        };
        context.output.status(format!(
            "Version {version} waits for Publish{same}. Publish or discard it in the Studio."
        ));
    }
    if !summary.creation.is_viewable_by_visitors {
        context.output.status("Visitors cannot open this creation, so it shows no public link.");
    }
    let view = CreationView {
        public_url: public_url(context, &summary.creation),
        studio_url: studio_url(context, id),
        summary,
        variants,
    };
    context.output.emit(&view, fields)
}

fn fields(view: &CreationView) -> Human {
    let summary = &view.summary;
    let creation = &summary.creation;
    let mut fields = vec![
        ("ID", creation.id.to_string()),
        ("Name", display_name(creation.public_display_name.as_deref())),
        ("Form", creation.form.to_string()),
    ];
    if creation.form == CreationForm::FileLink {
        fields.push(("File type", or_dash(summary.file_extension.as_ref())));
    } else {
        fields.push(("Kind", creation.kind.to_string()));
        fields.push(("Cover tone", creation.cover_tone.to_string()));
    }
    fields.extend([
        ("Short ID", or_dash(creation.short_id.as_ref())),
        ("Link", or_dash(view.public_url.as_ref())),
        ("Access", access_cell(summary)),
        ("Created", timestamp(creation.created_at)),
        ("Last changed", timestamp(creation.last_changed_at)),
        ("Live version", or_dash(summary.live_version)),
        ("Live since", or_dash(summary.live_since.map(timestamp))),
    ]);
    if let Some(ready) = summary.ready_version {
        let same = if summary.ready_changes_nothing { "  same files as live" } else { "" };
        fields.push(("Waits for Publish", format!("version {ready}{same}")));
    }
    if let Some(failed) = &summary.failed_download_name {
        fields.push(("Failed upload", failed.clone()));
    }
    fields.extend([
        ("Downloaded", summary.download_count.to_string()),
        ("Downloaded (30 days)", summary.downloads_last30_days.to_string()),
        ("Download size", bytes(summary.download_size)),
        ("Stored", bytes(summary.allocated_storage_size)),
        ("Traffic (30 days)", bytes(summary.traffic_last30_days)),
    ]);
    if let Some(status) = moderation(creation) {
        fields.push(("Moderation", status.to_owned()));
        fields.push(("Reason", or_dash(creation.moderation_reason.as_ref())));
    }
    for variant in &view.variants {
        let default = if variant.is_default { " [default]" } else { "" };
        let version = or_dash(variant.package.map(|package| package.version));
        fields.push((
            "Variant",
            format!("{}{default}  {}  version {version}", variant.variant_name, variant.variant_id),
        ));
    }
    fields.push(("Studio", or_dash(view.studio_url.as_ref())));
    Human::Fields(fields)
}

/// The moderation state while a moderation case holds the creation.
fn moderation(creation: &Creation) -> Option<&str> {
    let status = creation.moderation_status.as_str();
    (status != "None" && !status.is_empty()).then_some(status)
}

/// The public address of a creation when visitors can open it and the profile names the web app:
/// `/s/<short ID>` for a page, `/f/<short ID>` for a shared file.
fn public_url(context: &Context, creation: &Creation) -> Option<String> {
    if !creation.is_viewable_by_visitors {
        return None;
    }
    let short_id = creation.short_id.as_deref()?;
    let prefix = if creation.form == CreationForm::FileLink { "f" } else { "s" };
    let mut url = context.profile.profile.web_url.clone()?;
    url.path_segments_mut().ok()?.pop_if_empty().extend([prefix, short_id]);
    Some(url.to_string())
}

#[cfg(test)]
mod tests {
    use cdl_api::content::creations::Creation;
    use serde_json::json;

    use super::public_url;
    use crate::context::Context;

    fn creation(is_viewable_by_visitors: bool) -> Creation {
        serde_json::from_value(json!({
            "id": "00000000-0000-0000-0000-000000000001", "shortId": "fP2n6r", "form": "page",
            "kind": "other", "coverTone": "moss", "defaultVariantAccess": "private",
            "isViewableByVisitors": is_viewable_by_visitors,
            "createdAt": "2026-11-07T10:00:00Z", "lastChangedAt": "2026-11-07T10:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn gives_the_public_link_only_when_visitors_can_open_the_creation() {
        let context = Context::for_gateway("http://127.0.0.1:9");

        let visible = public_url(&context, &creation(true));
        let hidden = public_url(&context, &creation(false));

        assert_eq!(visible.as_deref(), Some("https://creative-downloads.com/s/fP2n6r"));
        assert_eq!(hidden, None);
    }
}
