crate::api_command!(
    "listAccountActivity",
    columns: ["id", "occurred_at", "action", "category", "outcome", "description"],
    rows: "entries"
);
