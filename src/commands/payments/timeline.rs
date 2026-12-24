crate::api_command!(
    "getPaymentTimeline",
    columns: ["occurred_at", "type", "severity", "actor", "reason_code"],
    rows: "entries"
);
