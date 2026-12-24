crate::api_command!(
    "getInvoiceSummary",
    columns: ["currency", "open_amount", "open_count", "overdue_amount", "overdue_count"],
    rows: "currencies"
);
