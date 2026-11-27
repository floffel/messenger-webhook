//! The envelope facts a consumer routes and deduplicates on.
//!
//! A webhook body carries more than the message: `WhatsApp` names the
//! receiving number once per `changes[].value`, Telegram numbers each delivery
//! with an `update_id` the message object does not repeat, and a failed
//! `WhatsApp` status says why it failed. None of that lives in the message's
//! own `raw` object, so the adapter must carry it onto each event.

#![cfg(all(feature = "whatsapp", feature = "telegram"))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use messenger_webhook::{Adapter, DeliveryStatus, TelegramAdapter, WhatsAppAdapter};
use serde_json::json;

fn whatsapp() -> WhatsAppAdapter {
    WhatsAppAdapter::new("app-secret-app-secret").unwrap()
}

fn telegram() -> TelegramAdapter {
    TelegramAdapter::new("bot-secret-bot-secret").unwrap()
}

#[test]
fn whatsapp_messages_and_statuses_carry_the_receiving_number() {
    let body = json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "WABA",
            "changes": [
                {
                    "field": "messages",
                    "value": {
                        "messaging_product": "whatsapp",
                        "metadata": {
                            "display_phone_number": "+49 30 123",
                            "phone_number_id": "111"
                        },
                        "messages": [{
                            "id": "wamid.in", "from": "4915112345678", "type": "text",
                            "timestamp": "1700000000", "text": { "body": "Hallo" }
                        }],
                        "statuses": [{
                            "id": "wamid.out", "recipient_id": "4915112345678",
                            "status": "read", "timestamp": "1700000001"
                        }]
                    }
                },
                {
                    "field": "messages",
                    "value": {
                        "messaging_product": "whatsapp",
                        "metadata": { "phone_number_id": 222 },
                        "messages": [{
                            "id": "wamid.two", "from": "4915112345678", "type": "text",
                            "text": { "body": "Zweite Nummer" }
                        }]
                    }
                }
            ]
        }]
    });
    let events = whatsapp().adapt(body.to_string().as_bytes()).unwrap();
    // Per value, messages come before statuses.
    assert_eq!(events.len(), 3);

    let message = &events[0];
    assert_eq!(message.external_id, "wamid.in");
    assert_eq!(message.account_id.as_deref(), Some("111"));
    assert_eq!(message.account_display.as_deref(), Some("+49 30 123"));
    assert_eq!(message.delivery_id, None);
    assert_eq!(message.conversation_type, None);

    // The second value's message belongs to its own number, and a numeric
    // phone_number_id is carried as its decimal rendering.
    let second = &events[2];
    assert_eq!(second.external_id, "wamid.two");
    assert_eq!(second.account_id.as_deref(), Some("222"));
    assert_eq!(second.account_display, None);

    // A status routes on the same metadata as a message.
    let status = &events[1];
    assert_eq!(status.status, Some(DeliveryStatus::Read));
    assert_eq!(status.account_id.as_deref(), Some("111"));
    assert_eq!(status.status_error, None);
}

#[test]
fn whatsapp_value_without_metadata_leaves_the_account_unset() {
    let body = json!({
        "entry": [{ "changes": [{ "value": {
            "statuses": [{ "id": "wamid.out", "status": "delivered" }]
        }}]}]
    });
    let events = whatsapp().adapt(body.to_string().as_bytes()).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].account_id, None);
    assert_eq!(events[0].account_display, None);
}

#[test]
fn whatsapp_failed_status_carries_the_first_error() {
    let body = json!({
        "entry": [{ "changes": [{ "value": {
            "metadata": { "phone_number_id": "111" },
            "statuses": [{
                "id": "wamid.out", "recipient_id": "4915112345678", "status": "failed",
                "errors": [
                    {
                        "code": 131_047,
                        "title": "Re-engagement message",
                        "message": "Re-engagement message",
                        "error_data": { "details": "More than 24 hours have passed" }
                    },
                    { "code": 1, "title": "second entry is ignored" }
                ]
            }]
        }}]}]
    });
    let events = whatsapp().adapt(body.to_string().as_bytes()).unwrap();
    let error = events[0]
        .status_error
        .as_ref()
        .expect("a failed status says why");
    assert_eq!(events[0].status, Some(DeliveryStatus::Failed));
    assert_eq!(error.code, Some(131_047));
    assert_eq!(error.title.as_deref(), Some("Re-engagement message"));
    assert_eq!(error.message.as_deref(), Some("Re-engagement message"));
    assert_eq!(
        error.details.as_deref(),
        Some("More than 24 hours have passed")
    );
}

#[test]
fn whatsapp_empty_or_non_object_error_entries_are_not_invented() {
    for errors in [json!([{}]), json!(["boom"]), json!([])] {
        let body = json!({
            "entry": [{ "changes": [{ "value": {
                "statuses": [{ "id": "wamid.out", "status": "failed", "errors": errors }]
            }}]}]
        });
        let events = whatsapp().adapt(body.to_string().as_bytes()).unwrap();
        assert_eq!(events[0].status_error, None, "errors = {errors}");
    }
}

#[test]
fn telegram_events_carry_the_update_id_and_chat_type() {
    let body = json!({
        "update_id": 9001,
        "message": {
            "message_id": 7,
            "date": 1_700_000_000,
            "chat": { "id": 42, "type": "private", "first_name": "Ada" },
            "from": { "id": 42, "is_bot": false, "first_name": "Ada" },
            "text": "Hallo"
        }
    });
    let events = telegram().adapt(body.to_string().as_bytes()).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].external_id, "7");
    assert_eq!(events[0].delivery_id.as_deref(), Some("9001"));
    assert_eq!(events[0].conversation_type.as_deref(), Some("private"));
    assert_eq!(events[0].account_id, None);
}

#[test]
fn telegram_edit_keeps_the_message_id_but_has_its_own_delivery() {
    let body = json!({
        "update_id": 9002,
        "edited_message": {
            "message_id": 7,
            "date": 1_700_000_000,
            "edit_date": 1_700_000_100,
            "chat": { "id": -100, "type": "supergroup", "title": "Haus" },
            "text": "Hallo (bearbeitet)"
        }
    });
    let events = telegram().adapt(body.to_string().as_bytes()).unwrap();
    assert_eq!(events[0].edit_of.as_deref(), Some("7"));
    assert_eq!(events[0].delivery_id.as_deref(), Some("9002"));
    assert_eq!(events[0].conversation_type.as_deref(), Some("supergroup"));
}

#[test]
fn telegram_reaction_carries_the_update_id_and_chat_type() {
    let body = json!({
        "update_id": 9003,
        "message_reaction": {
            "chat": { "id": 42, "type": "private" },
            "message_id": 5,
            "user": { "id": 42, "is_bot": false, "first_name": "Ada" },
            "date": 1_700_000_000,
            "old_reaction": [],
            "new_reaction": [{ "type": "emoji", "emoji": "👍" }]
        }
    });
    let events = telegram().adapt(body.to_string().as_bytes()).unwrap();
    assert_eq!(events[0].delivery_id.as_deref(), Some("9003"));
    assert_eq!(events[0].conversation_type.as_deref(), Some("private"));
    assert_eq!(events[0].reaction.as_ref().unwrap().emoji(), "👍");
}

#[test]
fn telegram_missing_update_id_or_chat_type_stays_unset() {
    let body = json!({
        "message": {
            "message_id": 7,
            "chat": { "id": 42, "type": "  " },
            "text": "Hallo"
        }
    });
    let events = telegram().adapt(body.to_string().as_bytes()).unwrap();
    assert_eq!(events[0].delivery_id, None);
    assert_eq!(events[0].conversation_type, None);
}
