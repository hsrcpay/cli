crate::api_command!(
    "listActiveEntitlements",
    columns: [
        "feature.lookup_key",
        "feature.name",
        "effective.type",
        "effective.limit",
        "effective.amount",
        "effective.value"
    ]
);
