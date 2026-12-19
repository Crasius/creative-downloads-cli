//! Links to the live version: which download or layer of it each new row continues.

use cdl_core::DepotRole;
use uuid::Uuid;

use crate::scan::ScannedBuild;
use crate::wire::{PackageTemplate, TemplateDepot};

/// The previous depot of each build, by build index. The server refuses a previous depot named
/// twice and one of the other role, so each one links at most once and only within its role: a
/// download to a previous download, a layer to a previous layer.
pub fn link_previous(builds: &[ScannedBuild], template: &PackageTemplate) -> Vec<Option<Uuid>> {
    let mut links: Vec<Option<Uuid>> = vec![None; builds.len()];
    let mut used = vec![false; template.depots.len()];

    let mut link_where =
        |links: &mut Vec<Option<Uuid>>, matches: &dyn Fn(&ScannedBuild, &TemplateDepot) -> bool| {
            for (build_index, build) in builds.iter().enumerate() {
                if links[build_index].is_some() {
                    continue;
                }
                let found = template.depots.iter().enumerate().find(|(depot_index, depot)| {
                    !used[*depot_index] && build.spec.role() == depot.role && matches(build, depot)
                });
                if let Some((depot_index, depot)) = found {
                    used[depot_index] = true;
                    links[build_index] = Some(depot.id);
                }
            }
        };

    link_where(&mut links, &|build, depot| build.spec.name == depot.display_name);
    link_where(&mut links, &|build, depot| {
        build.spec.platform().is_some()
            && build.spec.platform() == depot.platform
            && build.spec.architecture() == depot.architecture
            && unique_pair(builds, template, build)
    });

    for role in [DepotRole::Download, DepotRole::SharedLayer] {
        link_lone(builds, template, role, &mut links, &used);
    }
    links
}

/// A renamed build: the only build of a role links to the only previous depot of that role,
/// when neither linked before.
fn link_lone(
    builds: &[ScannedBuild],
    template: &PackageTemplate,
    role: DepotRole,
    links: &mut [Option<Uuid>],
    used: &[bool],
) {
    let of_role: Vec<usize> = builds
        .iter()
        .enumerate()
        .filter(|(_, build)| build.spec.role() == role)
        .map(|(index, _)| index)
        .collect();
    let previous_of_role: Vec<(usize, &TemplateDepot)> =
        template.depots.iter().enumerate().filter(|(_, depot)| depot.role == role).collect();
    if let ([build_index], [(depot_index, depot)]) =
        (of_role.as_slice(), previous_of_role.as_slice())
        && links[*build_index].is_none()
        && !used[*depot_index]
    {
        links[*build_index] = Some(depot.id);
    }
}

/// A platform pair links only when it names one build and one previous download; two Windows x64
/// builds cannot tell which previous one each continues.
fn unique_pair(builds: &[ScannedBuild], template: &PackageTemplate, build: &ScannedBuild) -> bool {
    let pair = (build.spec.platform(), build.spec.architecture());
    let in_builds =
        builds.iter().filter(|other| (other.spec.platform(), other.spec.architecture()) == pair);
    let in_template =
        template.depots.iter().filter(|depot| (depot.platform, depot.architecture) == pair);
    in_builds.count() == 1 && in_template.count() == 1
}
