//! The router of the demo gateway: one wiremock responder that matches method and path, checks the
//! bearer token and hands the request to the topic that serves it.
//!
//! The paths are those of the real gateway: `/content/v1/...` for the Content service and
//! `/creators/v1/...` for the Creator service. `/gate/<origin>/chunk` stands in for the upload
//! gate, which takes a chunk with its grant and without a bearer token. `POST /content/v1/media` takes the
//! image of the post recording.
//!
//! A topic answers with an [`Answer`]: a success or a [`Problem`]. For each problem, the router
//! writes one line that starts with [`UNSERVED`] to stderr. `docs/demo/render.sh` fails a
//! recording when the server log holds such a line, so a GIF never shows an error that nobody saw.

use std::sync::{Mutex, MutexGuard, PoisonError};

use cdl_api::content::creations::{CreationForm, CreationStatus};
use cdl_api::content::packages::{DepotSize, Package, PackageDepot, PackageVersion};
use cdl_api::content::variants::{SnapshotStatus, Variant, VariantDetail};
use cdl_core::DepotRole;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use wiremock::{Request, Respond, ResponseTemplate};

use crate::catalog::{
    self, LANTERN_KEEP, LANTERN_KEEP_CREATED_DAYS_AGO, PACKAGES, VARIANTS, VariantRow,
};
use crate::creator::CreatorState;
use crate::fixture::PreviousFile;
use crate::publish::{self, NEW_BUILD, NEW_PACKAGE, NEW_VERSION, PublishState, Published};
use crate::upload;

/// The start of the log line for a refused request. `docs/demo/render.sh` looks for it.
pub const UNSERVED: &str = "demo_server: unserved";

/// The asset ID of every image that a recording uploads.
const MEDIA_ASSET: Uuid = Uuid::from_u128(0x7c1e_94b2_d53a_4f08_b6e1_2a9d_c47f_8e30);

pub type Answer = Result<ResponseTemplate, Problem>;

/// An RFC 7807 problem, the error shape of the services.
#[derive(Debug)]
pub struct Problem {
    status: u16,
    detail: String,
}

impl Problem {
    fn response(&self) -> ResponseTemplate {
        ResponseTemplate::new(self.status).set_body_raw(
            json!({ "status": self.status, "detail": self.detail }).to_string(),
            "application/problem+json",
        )
    }
}

pub struct Gateway {
    /// The origin of this server, for the presigned chunk addresses.
    base: String,
    /// When the server started; the made-up history counts back from it.
    started: OffsetDateTime,
    previous: Vec<PreviousFile>,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    publish: PublishState,
    creator: CreatorState,
}

impl Gateway {
    pub fn new(base: String, previous: Vec<PreviousFile>) -> Self {
        Self {
            base,
            started: OffsetDateTime::now_utc(),
            previous,
            state: Mutex::new(State::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, request: &Request) -> Answer {
        let method = request.method.as_str();
        let segments: Vec<&str> =
            request.url.path_segments().map(Iterator::collect).unwrap_or_default();
        if let ["gate", _, "chunk"] = segments.as_slice() {
            if method != "PUT" {
                return Err(not_served(request));
            }
            let (sha256, length) = upload::granted_chunk(request)?;
            return upload::store_chunk(&sha256, length);
        }
        let bearer = request
            .headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("Bearer ") && value.len() > "Bearer ".len());
        if !bearer {
            return Err(problem(401, "The request carries no bearer token."));
        }
        match segments.as_slice() {
            ["content", "v1", path @ ..] => self.content(method, path, request),
            ["creators", "v1", path @ ..] => self.creators(method, path, request),
            _ => Err(not_served(request)),
        }
    }

    fn content(&self, method: &str, path: &[&str], request: &Request) -> Answer {
        let base = self.base.as_str();
        let lantern_keep = LANTERN_KEEP.to_string();
        match (method, path) {
            ("GET", ["creations", "summary"]) => {
                reply(200, &catalog::creation_page(self.started, &list_filter(request)?))
            }
            ("GET", ["creations", id, "summary"]) => {
                let summary = catalog::creation_summary_of(id, self.started)
                    .ok_or_else(|| problem(404, "The creation does not exist."))?;
                reply(200, &summary)
            }
            ("GET", ["creations", id, "variants"]) if *id == lantern_keep => {
                reply(200, &variants(self.started))
            }
            ("GET", ["creations", id, "variants", "details"]) if *id == lantern_keep => {
                let state = self.state();
                let details = VARIANTS.each_ref().map(|variant| {
                    variant_detail(variant, state.publish.published(), self.started)
                });
                reply(200, &details)
            }
            ("GET", ["variants", id, "details"]) => {
                let variant = VARIANTS
                    .iter()
                    .find(|variant| *id == variant.id.to_string())
                    .ok_or_else(|| problem(404, "The variant does not exist."))?;
                let state = self.state();
                reply(200, &variant_detail(variant, state.publish.published(), self.started))
            }
            ("GET", ["creations", id, "packages"]) if *id == lantern_keep => {
                reply(200, &packages(self.state().publish.published(), self.started))
            }
            ("GET", ["packages", id]) => {
                let package = packages(self.state().publish.published(), self.started)
                    .into_iter()
                    .find(|package| *id == package.id.to_string())
                    .ok_or_else(|| problem(404, "The version does not exist."))?;
                reply(200, &package)
            }
            ("GET", ["creations", id, "packages", "template"]) if *id == lantern_keep => {
                publish::template(&self.previous)
            }
            ("POST", ["creations", id, "package-plans"]) if *id == lantern_keep => {
                self.state().publish.open(request)
            }
            ("PUT", ["creations", _, "package-plans", plan, "downloads", download]) => {
                self.state().publish.write_row(plan, download, request)
            }
            ("POST", ["creations", _, "package-plans", plan, "chunks"]) => {
                upload::negotiate(&self.state().publish, &self.previous, base, plan, request)
            }
            ("POST", ["creations", _, "package-plans", plan, "files"]) => {
                upload::commit(&mut self.state().publish, plan, request)
            }
            ("GET", ["creations", _, "package-plans", plan, "progress"]) => {
                self.state().publish.progress(plan)
            }
            ("POST", ["creations", _, "package-plans", _, "cancel"]) => {
                self.state().publish.cancel();
                Ok(ResponseTemplate::new(204))
            }
            ("GET", ["creations", id, "progress"]) if *id == lantern_keep => {
                self.state().publish.creation_progress()
            }
            ("POST", ["media"]) => upload_media(request),
            _ => Err(not_served(request)),
        }
    }

    fn creators(&self, method: &str, path: &[&str], request: &Request) -> Answer {
        match (method, path) {
            ("GET", ["publishers", "me"]) => reply(200, &catalog::publisher(self.started)),
            ("GET", ["communities", id]) => CreatorState::get_community(id, self.started),
            ("GET", ["posts"]) => self.state().creator.list_posts(request, self.started),
            ("POST", ["posts"]) => self.state().creator.create_post(request),
            ("GET", ["posts", id]) => self.state().creator.get_post(id),
            ("PUT", ["posts", id]) => self.state().creator.save_post(id, request),
            ("POST", ["posts", id, "publish"]) => self.state().creator.publish_post(id),
            ("POST", ["access-tokens"]) => CreatorState::create_token(request),
            _ => Err(not_served(request)),
        }
    }
}

impl Respond for Gateway {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        self.answer(request).unwrap_or_else(|problem| {
            crate::report(&format!(
                "{UNSERVED} {} {}: {} {}",
                request.method,
                request.url.path(),
                problem.status,
                problem.detail
            ));
            problem.response()
        })
    }
}

/// A success. Every refusal is a [`Problem`] instead, so the router logs it. The body goes through
/// `serde_json` here, because `set_body_json` panics on a value that does not serialize.
pub fn reply(status: u16, body: &impl Serialize) -> Answer {
    let json = serde_json::to_vec(body)
        .map_err(|error| problem(500, format!("The demo gateway cannot write JSON: {error}.")))?;
    Ok(ResponseTemplate::new(status).set_body_raw(json, "application/json"))
}

pub fn problem(status: u16, detail: impl Into<String>) -> Problem {
    Problem { status, detail: detail.into() }
}

pub fn read_body<T: DeserializeOwned>(request: &Request) -> Result<T, Problem> {
    request
        .body_json()
        .map_err(|error| problem(400, format!("The request body is not valid: {error}.")))
}

/// `POST media`: the image of a post body. Every form with a `file` field gets the same asset ID.
fn upload_media(request: &Request) -> Answer {
    if !String::from_utf8_lossy(&request.body).contains("name=\"file\"") {
        return Err(problem(400, "The form has no file field."));
    }
    reply(200, &json!({ "assetId": MEDIA_ASSET }))
}

/// The `form`, `status` and `search` query values of the creation list. The server binds the two
/// enums by member name and refuses another value, so the demo does too.
fn list_filter(request: &Request) -> Result<catalog::ListFilter, Problem> {
    let mut filter = catalog::ListFilter::default();
    for (key, value) in request.url.query_pairs() {
        match (key.as_ref(), value.as_ref()) {
            ("form", "Page") => filter.form = Some(CreationForm::Page),
            ("form", "FileLink") => filter.form = Some(CreationForm::FileLink),
            ("status", "All") => filter.status = None,
            ("status", "Live") => filter.status = Some(CreationStatus::Live),
            ("status", "Drafts") => filter.status = Some(CreationStatus::Drafts),
            ("status", "NeedsYou") => filter.status = Some(CreationStatus::NeedsYou),
            ("form" | "status", other) => {
                return Err(problem(400, format!("The value '{other}' of '{key}' is not valid.")));
            }
            ("search", text) => filter.search = Some(text.to_owned()),
            _ => {}
        }
    }
    Ok(filter)
}

fn not_served(request: &Request) -> Problem {
    let path = request.url.path();
    problem(404, format!("The demo gateway does not serve {} {path}.", request.method))
}

/// `GET creations/{id}/variants`: the publish command looks up the default variant here.
fn variants(now: OffsetDateTime) -> [Variant; 2] {
    VARIANTS.each_ref().map(|variant| Variant {
        id: variant.id,
        creation_id: LANTERN_KEEP,
        display_name: variant.name.to_owned(),
        description: None,
        is_default: variant.is_default,
        is_password_protected: false,
        download_access: variant.access,
        required_access_tiers: Vec::new(),
        activated_at: catalog::served_package(variant.id)
            .map(|row| catalog::days_before(now, row.days_ago)),
        snapshot_status: None,
        created_at: catalog::days_before(now, LANTERN_KEEP_CREATED_DAYS_AGO),
        modified_at: None,
    })
}

/// A variant of "Lantern Keep" with the package it serves.
fn variant_detail(
    variant: &VariantRow,
    published: Option<&Published>,
    now: OffsetDateTime,
) -> VariantDetail {
    let fresh = published.filter(|package| package.variant == variant.id);
    let served = match (fresh, catalog::served_package(variant.id)) {
        (Some(package), _) => Some((
            PackageVersion { id: NEW_PACKAGE, version: NEW_VERSION },
            NEW_BUILD,
            package.size,
        )),
        (None, Some(row)) => {
            Some((PackageVersion { id: row.id, version: row.version }, row.build, row.size))
        }
        (None, None) => None,
    };
    let depots = served.map(|(_, build, size)| DepotSize {
        id: build,
        display_name: "build".to_owned(),
        size,
    });
    VariantDetail {
        variant_id: variant.id,
        variant_name: variant.name.to_owned(),
        is_default: variant.is_default,
        is_password_protected: false,
        download_access: variant.access,
        package: served.map(|(package, _, _)| package),
        download_count: variant.downloads,
        depots: depots.into_iter().collect(),
        snapshot_status: Some(SnapshotStatus {
            status: "Ready".to_owned(),
            preparing_package_id: None,
            error_message: None,
            last_updated: Some(catalog::days_before(now, 1)),
        }),
    }
}

/// The packages of "Lantern Keep": the made-up history and the one the recording published.
fn packages(published: Option<&Published>, now: OffsetDateTime) -> Vec<Package> {
    let fresh = published.map(|package| {
        let served_by = catalog::variant(package.variant).map(|row| (row.id, row.name));
        package_record(&PackageView {
            id: NEW_PACKAGE,
            version: NEW_VERSION,
            build: NEW_BUILD,
            build_name: &package.build_name,
            size: package.size,
            downloads: 0,
            served_by,
            published: package.at,
            notes: package.notes.as_deref(),
        })
    });
    let history = PACKAGES.iter().map(|row| {
        let replaced = published.is_some_and(|package| {
            row.served_by.is_some_and(|(variant, _)| variant == package.variant)
        });
        package_record(&PackageView {
            id: row.id,
            version: row.version,
            build: row.build,
            build_name: "build",
            size: row.size,
            downloads: row.downloads,
            served_by: row.served_by.filter(|_| !replaced),
            published: catalog::days_before(now, row.days_ago),
            notes: None,
        })
    });
    fresh.into_iter().chain(history).collect()
}

struct PackageView<'a> {
    id: Uuid,
    version: u32,
    build: Uuid,
    build_name: &'a str,
    size: u64,
    downloads: u64,
    served_by: Option<(Uuid, &'a str)>,
    published: OffsetDateTime,
    notes: Option<&'a str>,
}

fn package_record(view: &PackageView<'_>) -> Package {
    let (names, ids) = match view.served_by {
        Some((id, name)) => (vec![name.to_owned()], vec![id]),
        None => (Vec::new(), Vec::new()),
    };
    Package {
        id: view.id,
        creation_id: LANTERN_KEEP,
        version: view.version,
        created_at: view.published,
        download_count: view.downloads,
        total_size: view.size,
        shared_size: 0,
        depots: vec![PackageDepot {
            id: view.build,
            display_name: view.build_name.to_owned(),
            platform: None,
            architecture: None,
            size: view.size,
            shared_size: 0,
            role: DepotRole::Download,
            attached_depot_ids: Vec::new(),
        }],
        used_in_variants: names,
        used_in_variant_ids: ids,
        notes_document: view.notes.map(str::to_owned),
    }
}
