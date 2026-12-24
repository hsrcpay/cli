crate::api_command!(
    "listAccountPlatformSubscriptions",
    columns: ["id", "status", "plan.name", "current_period_end", "cancel_at_period_end"],
    rows: "data"
);
