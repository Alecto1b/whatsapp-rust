use super::*;
use wacore::client::context::GroupRoutingInfo;

async fn send(fixture: &GroupSendFixture) -> SendResult {
    fixture
        .client
        .send_message(fixture.group.clone(), wa::Message::text("hi"))
        .await
        .expect("group send")
}

fn members(result: &SendResult) -> Vec<(String, Option<String>)> {
    let mut members: Vec<_> = result
        .group_audience
        .as_ref()
        .expect("a group send reports its audience")
        .members()
        .map(|member| {
            (
                member.jid.to_string(),
                member.alternate.map(|jid| jid.to_string()),
            )
        })
        .collect();
    members.sort();
    members
}

#[tokio::test]
async fn a_lid_group_send_names_members_by_lid_with_their_numbers_and_leaves_us_out() {
    let fixture = GroupSendFixture::new_lid(2).await;
    let result = send(&fixture).await;
    let member = |lid: &str, pn: &str| (lid.to_string(), Some(format!("{pn}@s.whatsapp.net")));
    assert_eq!(
        members(&result),
        [
            member("200000000000010@lid", "5511000000010"),
            member("200000000000011@lid", "5511000000011"),
        ]
    );
}

#[tokio::test]
async fn the_audience_stays_as_sent_when_the_roster_changes_afterwards() {
    let fixture = GroupSendFixture::new().await;
    let first = send(&fixture).await;
    let at_send = [
        ("5511000000010@s.whatsapp.net".to_string(), None),
        ("5511000000011@s.whatsapp.net".to_string(), None),
    ];
    assert_eq!(members(&first), at_send);

    fixture
        .client
        .get_group_cache()
        .insert(
            fixture.group.clone(),
            Arc::new(GroupRoutingInfo::new(
                vec![fixture.member.clone()],
                AddressingMode::Pn,
            )),
        )
        .await;
    let second = send(&fixture).await;

    assert_eq!(members(&first), at_send);
    assert_eq!(members(&second), at_send[..1]);
}

#[tokio::test]
async fn a_direct_message_has_no_group_audience() {
    let (client, _transport) = crate::test_utils::create_iq_test_client().await;
    let (peer, _) = seed_dm_wire_namespace_state(&client).await;
    let result = client
        .send_message(peer, wa::Message::text("hi"))
        .await
        .expect("direct send");
    assert!(result.group_audience.is_none());
}
