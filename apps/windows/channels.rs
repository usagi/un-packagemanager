//! One preference per product and placement, outside the package transaction.
use crate::portable::{Manifest, Offer};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
pub use unpm_plan::versioning::Channel;

fn key(root: &Path, product: &str) -> Result<String> {
    ensure!(
        root.is_absolute(),
        crate::language::msg(crate::language::Msg::ChannelsAbsolutePathRequired)
    );
    let canonical = match root.canonicalize() {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = root.parent().context(crate::language::msg(
                crate::language::Msg::ChannelsUnknownDestination,
            ))?;
            parent
                .canonicalize()?
                .join(root.file_name().context(crate::language::msg(
                    crate::language::Msg::ChannelsUnknownDestination,
                ))?)
        }
        Err(e) => return Err(e.into()),
    };
    Ok(format!(
        "{}-{}.json",
        product,
        hex::encode(Sha256::digest(canonical.as_os_str().as_encoded_bytes()))
    ))
}
fn path(root: &Path) -> Result<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?);
    ensure!(
        dir.is_absolute(),
        crate::language::msg(crate::language::Msg::ChannelsInvalidSettingsLocation)
    );
    Ok(dir
        .join("UNPackageManager/channels-v1")
        .join(key(root, &Manifest::load(root)?.id)?))
}
pub fn load(root: &Path) -> Result<Channel> {
    match fs::read(path(root)?) {
        Ok(data) => Ok(serde_json::from_slice(&data).context(crate::language::msg(
            crate::language::Msg::ChannelsInvalidUpdateChannelSettings,
        ))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Channel::Stable),
        Err(e) => Err(e.into()),
    }
}
pub fn save(root: &Path, channel: Channel) -> Result<()> {
    let p = path(root)?;
    let parent = p.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(tmp.as_file_mut(), &channel)?;
    tmp.as_file().sync_all()?;
    tmp.persist(p)?;
    Ok(())
}
pub fn candidate(
    offers: &[Offer],
    installed: Option<&semver::Version>,
    channel: Channel,
) -> Option<usize> {
    offers
        .iter()
        .enumerate()
        .filter(|(_, o)| {
            channel.accepts(&o.version, o.prerelease)
                && installed.is_none_or(|v| o.version.cmp_precedence(v).is_gt())
        })
        .max_by(|(_, a), (_, b)| a.version.cmp_precedence(&b.version))
        .map(|(i, _)| i)
}
#[test]
fn placement_identity() -> Result<()> {
    let d = tempfile::tempdir()?;
    let p = d.path().join("配信");
    let before = key(&p, "unvet")?;
    fs::create_dir(&p)?;
    assert_eq!(before, key(&p, "unvet")?);
    assert_ne!(before, key(&p, "sample")?);
    assert_ne!(before, key(&d.path().join("B"), "unvet")?);
    Ok(())
}
