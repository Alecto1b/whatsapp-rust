use super::tests::{adv_wire_response, signed_key_index_bytes};
use super::*;
use crate::test_utils::{answer_iq, create_iq_test_client, decode_sent_iq, seed_adv_primary};
use std::time::Duration;
use wacore::store::traits::{DeviceInfo, DeviceListRecord};
use wacore_binary::builder::NodeBuilder;

fn member_reply(member: &Jid, child: wacore_binary::Node) -> wacore_binary::Node {
    let user = NodeBuilder::new("user")
        .attr("jid", member)
        .children([child])
        .build();
    NodeBuilder::new("iq")
        .attr("type", "result")
        .children([NodeBuilder::new("list").children([user]).build()])
        .build()
}

async fn refresh_with_bundle_reply(
    client: &std::sync::Arc<Client>,
    transport: &std::sync::Arc<crate::transport::mock::CapturingMockTransport>,
    member: &Jid,
    reply: &wacore_binary::Node,
) -> tokio::task::JoinHandle<Result<Vec<Jid>, DeviceSyncError>> {
    let running = client.clone();
    let user = member.clone();
    let refresh = tokio::spawn(async move { running.refresh_group_user_devices(vec![user]).await });
    let sync = decode_sent_iq(transport, 0).await;
    answer_iq(
        client,
        &sync.get().attrs().optional_string("id").unwrap(),
        &adv_wire_response(member, signed_key_index_bytes(vec![1], 1)),
    )
    .await;
    let bundle = decode_sent_iq(transport, 1).await;
    assert!(bundle.get().get_optional_child("key").is_some());
    answer_iq(
        client,
        &bundle.get().attrs().optional_string("id").unwrap(),
        reply,
    )
    .await;
    refresh
}

#[tokio::test]
async fn group_bundle_member_errors_preserve_throttling_and_server_failures() {
    for (code, backoff) in [(429, None), (503, None), (403, Some(15))] {
        let (client, transport) = create_iq_test_client().await;
        let member = Jid::lid("100000000000131");
        let error = NodeBuilder::new("error").attr("code", code.to_string());
        let error = match backoff {
            Some(seconds) => error.attr("backoff", seconds.to_string()),
            None => error,
        };
        let reply = member_reply(&member, error.build());
        let refresh = refresh_with_bundle_reply(&client, &transport, &member, &reply).await;
        let failure = tokio::time::timeout(Duration::from_secs(5), refresh)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        let rejection = crate::ErrorChainExt::server_rejection(&failure).unwrap();
        assert_eq!((rejection.code, rejection.backoff), (code, backoff));
        assert_eq!(transport.sent_count(), 2);
        client.signal_shutdown_sync();
    }
}

#[tokio::test]
async fn refused_group_bundle_requires_an_identity_that_verifies_the_device_list() {
    for (per_user, valid) in [(false, true), (false, false), (true, true), (true, false)] {
        let (client, transport) = create_iq_test_client().await;
        let member = Jid::lid("100000000000131");
        let refusal = if per_user {
            member_reply(
                &member,
                NodeBuilder::new("error").attr("code", "403").build(),
            )
        } else {
            NodeBuilder::new("iq")
                .attr("type", "error")
                .children([NodeBuilder::new("error").attr("code", "400").build()])
                .build()
        };
        let refresh = refresh_with_bundle_reply(&client, &transport, &member, &refusal).await;
        let request = decode_sent_iq(&transport, 2).await;
        assert_eq!(
            request
                .get()
                .get_optional_child("identity")
                .unwrap()
                .get_optional_child("user")
                .unwrap()
                .attrs()
                .optional_jid("jid")
                .as_ref(),
            Some(&member)
        );
        let key = if valid {
            *crate::test_utils::adv_test_account()
                .public_key
                .public_key_bytes()
        } else {
            *wacore::libsignal::protocol::KeyPair::generate(
                &mut rand::make_rng::<rand::rngs::StdRng>(),
            )
            .public_key
            .public_key_bytes()
        };
        answer_iq(
            &client,
            &request.get().attrs().optional_string("id").unwrap(),
            &member_reply(
                &member,
                NodeBuilder::new("identity").bytes(key.to_vec()).build(),
            ),
        )
        .await;
        let devices = tokio::time::timeout(Duration::from_secs(5), refresh)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(devices.contains(&member.with_device(2)), valid);
        assert_eq!(
            client.cached_adv_account_identity(&member).await.unwrap(),
            valid.then_some(key)
        );
        client.signal_shutdown_sync();
    }
}

#[tokio::test]
async fn cold_group_registry_progress_preserves_current_devices_and_strict_refresh_fences() {
    for freshness in [
        crate::cache::Freshness::CachePreferred,
        crate::cache::Freshness::Refresh,
    ] {
        for complete_fill in [false, true] {
            let (client, transport) = create_iq_test_client().await;
            let first = Jid::pn("12025550131");
            let second = Jid::pn("12025550132");
            for user in [&first, &second] {
                seed_adv_primary(&client, user).await;
            }
            let running = client.clone();
            let users = vec![first.clone(), second.clone()];
            let mut operation = tokio::spawn(async move {
                match freshness {
                    crate::cache::Freshness::CachePreferred => {
                        running.get_group_user_devices_owned(users).await
                    }
                    crate::cache::Freshness::Refresh => running
                        .refresh_group_user_devices(users)
                        .await
                        .map(|devices| (devices, true)),
                }
            });
            let mut requests = 0;
            let result = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    tokio::select! {
                        result = &mut operation => break result.unwrap(),
                        iq = decode_sent_iq(&transport, requests) => {
                            assert!(requests < DEVICE_REFRESH_MAX_ATTEMPTS);
                            let requested: Vec<_> = iq.get().get_optional_child("usync").unwrap()
                                .get_optional_child("list").unwrap().children().unwrap().iter()
                                .map(|user| user.attrs().optional_jid("jid").unwrap()).collect();
                            assert!(requested.iter().all(|user| user == &first || user == &second));
                            if requested.contains(&first) {
                                // Discovery can publish current registry data while an IQ is in flight.
                                // A request that still includes this resolved contact races that publication again.
                                for user in std::iter::once(&first).chain(complete_fill.then_some(&second)) {
                                    client.update_device_list(DeviceListRecord {
                                        user: user.user.as_str().into(),
                                        devices: [DeviceInfo::new(0, None), DeviceInfo::new(7, Some(1))].into(),
                                        raw_id: Some(1), timestamp: 2, phash: None,
                                    }).await.unwrap();
                                }
                            } else {
                                assert_eq!(requested, vec![second.clone()]);
                            }
                            let rows: Vec<_> = requested.iter().map(|user| {
                                adv_wire_response(user, signed_key_index_bytes(vec![1], 1))
                                    .get_optional_child("usync").unwrap().get_optional_child("list").unwrap()
                                    .children().unwrap()[0].clone()
                            }).collect();
                            let response = NodeBuilder::new("iq").attr("type", "result")
                                .children([NodeBuilder::new("usync")
                                    .children([NodeBuilder::new("list").children(rows).build()]).build()]).build();
                            let id = iq.get().attrs().optional_string("id").unwrap().into_owned();
                            requests += 1;
                            answer_iq(&client, &id, &response).await;
                        }
                    }
                }
            }).await.unwrap();
            client.signal_shutdown_sync();
            match freshness {
                crate::cache::Freshness::CachePreferred => {
                    let (devices, complete) = result.unwrap();
                    assert!(complete);
                    assert!(devices.contains(&first.with_device(7)));
                    assert!(
                        !devices.contains(&first.with_device(2)),
                        "the rejected reply must not replace the current registry"
                    );
                    assert!(devices.contains(&second.with_device(if complete_fill {
                        7
                    } else {
                        2
                    })));
                    assert_eq!(requests, if complete_fill { 1 } else { 2 });
                }
                crate::cache::Freshness::Refresh => {
                    assert!(
                        result
                            .unwrap_err()
                            .to_string()
                            .contains("device registry kept changing")
                    );
                    assert_eq!(requests, DEVICE_REFRESH_MAX_ATTEMPTS);
                }
            }
        }
    }
}
