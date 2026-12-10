use super::{Draft, Status, Store};
use rusqlite::Result;

#[test]
fn tag_changes_only_update_the_requested_host_links() -> Result<()> {
    let mut store = Store::in_memory()?;
    let group = store.create_group("研发", None, 0)?;
    let mut draft = Draft::new(group, Some("共享"));
    for address in ["127.0.0.1", "127.0.0.2"] {
        draft.address = address.into();
        store.save(
            draft.storage_update(),
            &draft.endpoint().unwrap(),
            Some(Status::Online),
            None,
        )?;
    }
    let before = store.read()?;
    let first = &before.hosts[0];
    store.update_host_tags(first.id, ["另一处添加"], [])?;
    store.update_host_tags(first.id, ["新标签"], ["共享"])?;
    store.update_host_tags(first.id, ["新标签"], ["共享"])?;

    let after = store.read()?;
    assert_eq!(after.hosts[0].tags, ["另一处添加", "新标签"]);
    assert_eq!(after.hosts[0].endpoint, first.endpoint);
    assert_eq!(after.hosts[0].status, Status::Online);
    assert_eq!(after.hosts[1].tags, ["共享"]);
    assert!(after.tags.iter().any(|tag| tag == "共享"));
    assert!(store.update_host_tags(-1, ["失败时不保留"], []).is_err());
    assert_eq!(store.read()?.tags, after.tags);
    Ok(())
}

#[test]
fn saves_subgroups_and_detaches_credentials_when_host_identity_changes() -> Result<()> {
    let mut store = Store::in_memory()?;
    let parent = store.create_group("工作", None, 0)?;
    let child = store.create_group("内网", parent.id, 6)?;
    let mut draft = Draft::new(child.clone(), None);
    draft.address = "127.0.0.1".into();
    let endpoint = draft.endpoint().unwrap();
    store.save(
        draft.storage_update(),
        &endpoint,
        None,
        Some("first-reference"),
    )?;

    let inventory = store.read()?;
    let host = &inventory.hosts[0];
    assert_eq!(inventory.path(&host.group), "工作 › 内网");
    assert!(inventory.in_group(host, &parent));
    assert_eq!(host.group.color, 6);
    let mut draft = Draft::edit(host);
    draft.notes = "备注".into();
    assert_eq!(
        store.save(draft.storage_update(), &endpoint, None, None)?,
        None
    );
    assert_eq!(
        store.read()?.hosts[0].credential_id.as_deref(),
        Some("first-reference")
    );
    draft.port = "2222".into();
    assert_eq!(
        store
            .save(
                draft.storage_update(),
                &draft.endpoint().unwrap(),
                None,
                None
            )?
            .as_deref(),
        Some("first-reference")
    );
    assert!(store.read()?.hosts[0].credential_id.is_none());
    Ok(())
}

#[test]
fn latest_connection_result_survives_metadata_edits() -> Result<()> {
    let mut store = Store::in_memory()?;
    let group = store.create_group("研发", None, 0)?;
    let mut draft = Draft::new(group, Some("测试"));
    draft.address = "127.0.0.1".into();
    let endpoint = draft.endpoint().unwrap();
    store.save(draft.storage_update(), &endpoint, None, None)?;
    let host = store.read()?.hosts.remove(0);
    assert_eq!(host.status, Status::Unknown);

    let first = store.start_attempt(host.id, &endpoint, None)?.unwrap();
    let second = store.start_attempt(host.id, &endpoint, None)?.unwrap();
    store.record_attempt(host.id, second, Status::Online)?;
    store.record_attempt(host.id, first, Status::Offline)?;

    let mut draft = Draft::edit(&host);
    draft.notes = "新备注".into();
    draft.tags.push("本地".into());
    store.save(draft.storage_update(), &endpoint, None, None)?;
    let host = store.read()?.hosts.remove(0);
    assert_eq!(host.status, Status::Online);
    assert_eq!(host.tags, ["本地", "测试"]);

    let last = store.start_attempt(host.id, &endpoint, None)?.unwrap();
    store.record_attempt(host.id, last, Status::Offline)?;
    assert_eq!(store.read()?.hosts[0].status, Status::Offline);

    draft.port = "2222".into();
    store.save(
        draft.storage_update(),
        &draft.endpoint().unwrap(),
        None,
        None,
    )?;
    store.record_attempt(host.id, last, Status::Online)?;
    assert_eq!(store.read()?.hosts[0].status, Status::Unknown);
    Ok(())
}

#[test]
fn status_refresh_checks_all_saved_endpoints_and_discards_stale_results() -> Result<()> {
    let mut store = Store::in_memory()?;
    let group = store.create_group("研发", None, 0)?;
    let mut draft = Draft::new(group, None);
    draft.address = "127.0.0.1".into();
    draft.port = "2222".into();
    store.save(
        draft.storage_update(),
        &draft.endpoint().unwrap(),
        None,
        None,
    )?;
    let mut draft = Draft::new(super::Group::ungrouped(), None);
    draft.address = "::1".into();
    store.save(
        draft.storage_update(),
        &draft.endpoint().unwrap(),
        None,
        None,
    )?;

    let probes = store.start_status_refresh()?;
    assert_eq!(probes.len(), 2);
    let first = probes
        .iter()
        .find(|probe| probe.address == "127.0.0.1")
        .unwrap();
    let second = probes.iter().find(|probe| probe.address == "::1").unwrap();
    assert_eq!(first.port, 2222);
    assert_eq!(second.port, 22);

    let inventory = store.read()?;
    let host = inventory
        .hosts
        .iter()
        .find(|host| host.id == second.id)
        .unwrap();
    let mut changed = Draft::edit(host);
    changed.port = "2200".into();
    store.save(
        changed.storage_update(),
        &changed.endpoint().unwrap(),
        None,
        None,
    )?;
    store.record_status_refresh(vec![
        (first.id, first.attempt, Status::Online),
        (second.id, second.attempt, Status::Offline),
    ])?;

    let inventory = store.read()?;
    assert_eq!(
        inventory
            .hosts
            .iter()
            .find(|host| host.id == first.id)
            .unwrap()
            .status,
        Status::Online
    );
    assert_eq!(
        inventory
            .hosts
            .iter()
            .find(|host| host.id == second.id)
            .unwrap()
            .status,
        Status::Unknown
    );
    Ok(())
}
