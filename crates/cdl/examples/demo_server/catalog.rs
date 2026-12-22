//! The made-up account that the demo gateway serves: the publisher "Northwind Studio", its pages
//! and its shared file, the variants and package history of "Lantern Keep", and the older posts of
//! its community "Northwind Insiders".
//!
//! The IDs are fixed, because the tapes in `docs/demo` type three of them: the creation
//! [`LANTERN_KEEP`], its variant [`BETA`] and the community [`INSIDERS`]. Dates count back from
//! the start of the server, so every recording shows a recent history.

use cdl_api::content::access::{DownloadAccess, MembershipSource};
use cdl_api::content::creations::{
    CoverTone, Creation, CreationForm, CreationKind, CreationPage, CreationStatus, CreationSummary,
};
use cdl_api::creator::post::{PostAccess, PostStatus};
use cdl_api::creator::publisher::{Publisher, PublisherMember};
use time::{Duration, OffsetDateTime, Time};
use uuid::Uuid;

/// The user that owns the account (the `sub` claim of the demo access token).
pub const OWNER: Uuid = Uuid::from_u128(0x2f7c_9e14_6b3a_4d8e_9c51_a0e7_b4d2_6f83);
pub const PUBLISHER: Uuid = Uuid::from_u128(0x5d0f_6a4e_8b1c_4f3a_9e27_1c6b_8d4a_2f90);
pub const LANTERN_KEEP: Uuid = Uuid::from_u128(0x3b9d_2c71_5e4a_4f86_a1c3_7d20_e9b6_f415);
pub const STABLE: Uuid = Uuid::from_u128(0xc1a7_e5d3_9b24_4f60_8e1d_3a5c_7b9d_2e48);
pub const BETA: Uuid = Uuid::from_u128(0x6e2b_8f40_d1c9_4a37_b05e_8f3d_1c6a_9b27);
pub const INSIDERS: Uuid = Uuid::from_u128(0x9c4e_1a7b_2f5d_4b83_a6e0_d7b1_c3f5_e902);

/// The build (download) of version 3 that the next package of "Lantern Keep" continues.
pub const PREVIOUS_BUILD: Uuid = Uuid::from_u128(0x0b5e_93c2_7a14_4d6f_8e20_c4a9_1f7d_3b68);

pub const LANTERN_KEEP_CREATED_DAYS_AGO: i64 = 174;

/// One creation of the account as the list shows it.
struct CreationRow {
    id: Uuid,
    name: &'static str,
    short_id: &'static str,
    form: CreationForm,
    /// The type of the one file of a shared file.
    file_extension: Option<&'static str>,
    /// A shared file has the kind that the server gives every new creation.
    kind: CreationKind,
    cover_tone: CoverTone,
    /// The level of the default variant.
    access: DownloadAccess,
    access_varies: bool,
    default_variant: Uuid,
    variant_count: u32,
    download_size: u64,
    downloads: u64,
    /// The version that the default variant serves, and the days since it went live there.
    live: Option<(u32, i64)>,
    created_days_ago: i64,
    /// Days since the last change by the creator or the last new live version.
    changed_days_ago: i64,
}

/// Last changed first, as the list endpoint answers.
const CREATIONS: [CreationRow; 5] = [
    CreationRow {
        id: Uuid::from_u128(0x71c4_a9e8_0d26_4b5f_93a7_e8b2_f61c_0d59),
        name: "Ruins Tileset",
        short_id: "rT4x9q",
        form: CreationForm::Page,
        file_extension: None,
        kind: CreationKind::Model3D,
        cover_tone: CoverTone::Slate,
        access: DownloadAccess::Private,
        access_varies: false,
        default_variant: Uuid::from_u128(0x4f8a_2d61_c3b7_4e09_a5d2_6b1e_8c7f_3a40),
        variant_count: 1,
        download_size: 0,
        downloads: 0,
        live: None,
        created_days_ago: 6,
        changed_days_ago: 2,
    },
    CreationRow {
        id: LANTERN_KEEP,
        name: "Lantern Keep",
        short_id: "lK7d2m",
        form: CreationForm::Page,
        file_extension: None,
        kind: CreationKind::Game,
        cover_tone: CoverTone::Amber,
        access: DownloadAccess::Public,
        access_varies: true,
        default_variant: STABLE,
        variant_count: 2,
        download_size: 369_901_158,
        downloads: 18_342,
        live: Some((2, 73)),
        created_days_ago: LANTERN_KEEP_CREATED_DAYS_AGO,
        changed_days_ago: 24,
    },
    CreationRow {
        id: Uuid::from_u128(0x0e57_b2c9_4a16_4d83_9f0b_6c3e_a8d1_5f72),
        name: "Lantern Keep soundtrack",
        short_id: "tR8k3z",
        form: CreationForm::FileLink,
        file_extension: Some("zip"),
        kind: CreationKind::Other,
        cover_tone: CoverTone::Indigo,
        access: DownloadAccess::Public,
        access_varies: false,
        default_variant: Uuid::from_u128(0x5b19_e7d4_0c62_48af_a3e5_d9f1_2b7c_4e08),
        variant_count: 1,
        download_size: 84_213_760,
        downloads: 640,
        live: Some((1, 31)),
        created_days_ago: 31,
        changed_days_ago: 31,
    },
    CreationRow {
        id: Uuid::from_u128(0xd25e_8b13_7f40_4c9a_8e6b_51a3_c09d_7e24),
        name: "Retro Sound Kit",
        short_id: "sK3v8w",
        form: CreationForm::Page,
        file_extension: None,
        kind: CreationKind::SamplePack,
        cover_tone: CoverTone::Plum,
        access: DownloadAccess::LinkOnly,
        access_varies: false,
        default_variant: Uuid::from_u128(0x93d1_5c7a_e248_4b6f_8a03_f7c2_d19e_6b85),
        variant_count: 1,
        download_size: 247_869_440,
        downloads: 1_204,
        live: Some((2, 61)),
        created_days_ago: 257,
        changed_days_ago: 61,
    },
    CreationRow {
        id: Uuid::from_u128(0x8a61_f0d4_2c3b_47e9_b5d8_0e9f_4a7c_1b62),
        name: "Forest Pack",
        short_id: "fP2n6r",
        form: CreationForm::Page,
        file_extension: None,
        kind: CreationKind::Print3D,
        cover_tone: CoverTone::Moss,
        access: DownloadAccess::Members,
        access_varies: false,
        default_variant: Uuid::from_u128(0xe7b0_4a29_6d1c_4f83_b9e5_2c8a_0f6d_1e37),
        variant_count: 1,
        download_size: 1_932_735_283,
        downloads: 2_915,
        live: Some((7, 95)),
        created_days_ago: 337,
        changed_days_ago: 95,
    },
];

pub struct VariantRow {
    pub id: Uuid,
    pub name: &'static str,
    pub is_default: bool,
    pub access: DownloadAccess,
    pub downloads: u64,
}

pub const VARIANTS: [VariantRow; 2] = [
    VariantRow {
        id: STABLE,
        name: "stable",
        is_default: true,
        access: DownloadAccess::Public,
        downloads: 16_980,
    },
    VariantRow {
        id: BETA,
        name: "beta",
        is_default: false,
        access: DownloadAccess::LinkOnly,
        downloads: 1_362,
    },
];

/// One package of "Lantern Keep" before the recording publishes the next one.
pub struct PackageRow {
    pub id: Uuid,
    pub version: u32,
    pub build: Uuid,
    pub size: u64,
    pub downloads: u64,
    /// The variant that serves the package before the recording.
    pub served_by: Option<(Uuid, &'static str)>,
    pub days_ago: i64,
}

/// Oldest first.
pub const PACKAGES: [PackageRow; 3] = [
    PackageRow {
        id: Uuid::from_u128(0x1d6c_8e02_b3f5_4a97_8c41_e09b_7d2a_5f16),
        version: 1,
        build: Uuid::from_u128(0x6a2f_0c8e_51d7_4b39_9e64_a1f8_3c0b_d725),
        size: 312_918_016,
        downloads: 4_212,
        served_by: None,
        days_ago: 136,
    },
    PackageRow {
        id: Uuid::from_u128(0xa8f3_5b1e_0c74_4d2a_9b86_37e1_c5d0_f249),
        version: 2,
        build: Uuid::from_u128(0xf13b_7d5a_9e20_4c86_a7f1_0d4c_e82b_9a63),
        size: 369_901_158,
        downloads: 12_768,
        served_by: Some((STABLE, "stable")),
        days_ago: 73,
    },
    PackageRow {
        id: Uuid::from_u128(0x5e9a_2c47_d8b1_4f03_a6e2_9c5d_1b78_e430),
        version: 3,
        build: PREVIOUS_BUILD,
        size: 387_456_087,
        downloads: 1_362,
        served_by: Some((BETA, "beta")),
        days_ago: 24,
    },
];

/// A post of the community from before the recording, newest first.
pub struct PostRow {
    pub id: Uuid,
    pub title: &'static str,
    pub status: PostStatus,
    pub access: PostAccess,
    pub published_days_ago: Option<i64>,
    pub modified_days_ago: i64,
}

pub const POSTS: [PostRow; 3] = [
    PostRow {
        id: Uuid::from_u128(0x2c81_f5a0_9d3e_4b67_8f12_d6a4_0e9c_7b35),
        title: "Making the Flooded Crypt",
        status: PostStatus::Draft,
        access: PostAccess::Members,
        published_days_ago: None,
        modified_days_ago: 2,
    },
    PostRow {
        id: Uuid::from_u128(0xb4e7_19c3_5a2d_4f80_9e6b_c8f1_a03d_6e72),
        title: "Devlog 11: fog and light",
        status: PostStatus::Published,
        access: PostAccess::Public,
        published_days_ago: Some(17),
        modified_days_ago: 17,
    },
    PostRow {
        id: Uuid::from_u128(0x7f02_d8b6_3e1a_4c95_b24f_60e9_d1a7_c38b),
        title: "Lantern Keep 0.8.2 hotfix",
        status: PostStatus::Published,
        access: PostAccess::Public,
        published_days_ago: Some(38),
        modified_days_ago: 38,
    },
];

/// A point in the made-up history: `days` before `now`, at a working hour that the day number
/// picks, so the dates of a list do not all show the same time.
pub fn days_before(now: OffsetDateTime, days: i64) -> OffsetDateTime {
    let day = days.rem_euclid(60);
    let [hour, minute, second] = [9 + day % 9, day * 13 % 60, day * 7 % 60]
        .map(|part| u8::try_from(part).expect("each part lies below 60"));
    let time = Time::from_hms(hour, minute, second).expect("09:00 to 17:59 is a time of day");
    (now - Duration::days(days)).replace_time(time)
}

/// `GET creators/v1/publishers/me`.
pub fn publisher(now: OffsetDateTime) -> Publisher {
    Publisher {
        id: PUBLISHER,
        display_name: "Northwind Studio".to_owned(),
        slug: "northwind-studio".to_owned(),
        bio: Some("Two people making small games and asset packs.".to_owned()),
        avatar_media_asset_id: None,
        cover_media_asset_id: None,
        owner_user_id: OWNER.to_string(),
        created_at: days_before(now, 412),
        members: vec![PublisherMember { user_id: OWNER.to_string(), role: "Owner".to_owned() }],
        about: String::new(),
    }
}

/// The filters of `GET content/v1/creations/summary`. `None` matches every value, as on the server.
#[derive(Debug, Default)]
pub struct ListFilter {
    pub form: Option<CreationForm>,
    pub status: Option<CreationStatus>,
    pub search: Option<String>,
}

impl ListFilter {
    /// The demo has no version that waits for Publish, no failed upload and no moderation notice,
    /// so `NeedsYou` matches no creation.
    fn admits(&self, row: &CreationRow) -> bool {
        let form = self.form.is_none_or(|form| form == row.form);
        let status = self.status.is_none_or(|status| match status {
            CreationStatus::Live => row.live.is_some(),
            CreationStatus::Drafts => row.live.is_none(),
            CreationStatus::NeedsYou => false,
        });
        let search = self
            .search
            .as_deref()
            .is_none_or(|text| row.name.to_lowercase().contains(&text.to_lowercase()));
        form && status && search
    }
}

/// `GET content/v1/creations/summary`: one page with every creation that the filter admits.
pub fn creation_page(now: OffsetDateTime, filter: &ListFilter) -> CreationPage {
    let items = CREATIONS
        .iter()
        .filter(|row| filter.admits(row))
        .map(|row| creation_summary(row, now))
        .collect();
    CreationPage { items, next_token: None }
}

/// `GET content/v1/creations/{id}/summary`.
pub fn creation_summary_of(id: &str, now: OffsetDateTime) -> Option<CreationSummary> {
    CREATIONS.iter().find(|row| id == row.id.to_string()).map(|row| creation_summary(row, now))
}

/// The Patreon campaign of the publisher. The server refuses `members` for a variant without a tier
/// of a source that its page names, so every members-only page names this source.
fn membership_sources(row: &CreationRow) -> Vec<MembershipSource> {
    if row.access != DownloadAccess::Members {
        return Vec::new();
    }
    vec![MembershipSource {
        provider_key: "patreon".to_owned(),
        external_community_id: "1000001".to_owned(),
        community_display_name: Some("Northwind Studio".to_owned()),
        community_url: None,
    }]
}

/// The server answer for visitors. Every variant of a demo creation with more than one variant is
/// live and not private, so the default variant decides.
fn is_viewable_by_visitors(row: &CreationRow) -> bool {
    row.live.is_some() && row.access != DownloadAccess::Private
}

fn creation_summary(row: &CreationRow, now: OffsetDateTime) -> CreationSummary {
    let changed = days_before(now, row.changed_days_ago);
    CreationSummary {
        creation: Creation {
            id: row.id,
            public_display_name: Some(row.name.to_owned()),
            short_id: Some(row.short_id.to_owned()),
            form: row.form,
            kind: row.kind,
            cover_tone: row.cover_tone,
            default_variant_access: row.access,
            access_varies: row.access_varies,
            membership_sources: membership_sources(row),
            has_packages: row.live.is_some(),
            header_image_blob_id: None,
            cover_image_blob_id: None,
            thumbnail_image_blob_id: None,
            moderation_status: "None".to_owned(),
            moderation_reason: None,
            variants: None,
            is_viewable_by_visitors: is_viewable_by_visitors(row),
            created_at: days_before(now, row.created_days_ago),
            modified_at: Some(changed),
            last_changed_at: changed,
        },
        default_variant_id: row.default_variant,
        default_variant_display_name: "stable".to_owned(),
        variant_count: row.variant_count,
        download_size: row.download_size,
        download_count: row.downloads,
        allocated_storage_size: row.download_size,
        traffic_last30_days: row.download_size * 140,
        live_version: row.live.map(|(version, _)| version),
        live_since: row.live.map(|(_, days)| days_before(now, days)),
        downloads_last30_days: row.downloads / 12,
        has_active_upload: false,
        ready_version: None,
        ready_variant_id: None,
        ready_plan_id: None,
        ready_changes_nothing: false,
        failed_download_name: None,
        file_extension: row.file_extension.map(str::to_owned),
    }
}

pub fn variant(id: Uuid) -> Option<&'static VariantRow> {
    VARIANTS.iter().find(|row| row.id == id)
}

/// The package that a variant of "Lantern Keep" serves before the recording.
pub fn served_package(variant: Uuid) -> Option<&'static PackageRow> {
    PACKAGES.iter().find(|row| row.served_by.is_some_and(|(id, _)| id == variant))
}
