//! Operations without a command, each with why. `hsrcpay api` can still send them.

const PUBLIC: &str = "a public or token route for the buyer's browser";
const OAUTH: &str = "the sign-in itself; see `login` and `logout`";
const STREAM: &str = "a live event stream";
const BUYER: &str = "card data or a step of the buyer";
const OWNERSHIP: &str = "creating, deleting or transferring an account is done in the dashboard";
const PERSON: &str = "about the person, not an account; only their own session may";
const DASHBOARD: &str = "neither a sign-in nor a secret key may call it (members and installations)";

pub const LEFT_OUT: &[(&str, &str)] = &[
    ("redirectPaymentLink", PUBLIC),
    ("getCheckoutSessionByToken", PUBLIC),
    ("patchCheckoutSessionCustomerAmount", PUBLIC),
    ("prepareCheckoutSession", PUBLIC),
    ("useCheckoutSessionWallet", PUBLIC),
    ("getV1PublicInvoicesByToken", PUBLIC),
    ("payInvoiceByToken", PUBLIC),
    ("getV1One-time-linksById", PUBLIC),
    ("createOAuthAuthorization", OAUTH),
    ("createOAuthToken", OAUTH),
    ("revokeOAuthToken", OAUTH),
    ("getOAuthClient", OAUTH),
    ("getOAuthInstallation", OAUTH),
    ("verifyStepUp", "a step of the dashboard"),
    ("streamCheckoutSessionEventsByToken", STREAM),
    ("streamPaymentEvents", STREAM),
    ("streamWebhookEvents", STREAM),
    ("confirmPayment", BUYER),
    ("continuePayment", BUYER),
    ("preparePayment", BUYER),
    ("lookupCard", BUYER),
    ("createAccount", OWNERSHIP),
    // Only sandboxes can be deleted, and a command for the account in use would do so without a question.
    ("deleteAccount", OWNERSHIP),
    ("listAccountTransfers", OWNERSHIP),
    ("requestAccountTransfer", OWNERSHIP),
    ("acceptAccountTransfer", OWNERSHIP),
    ("cancelAccountTransfer", OWNERSHIP),
    ("rejectAccountTransfer", OWNERSHIP),
    ("listUserNotifications", PERSON),
    ("listAccountInvitations", DASHBOARD),
    ("listAccountMemberships", DASHBOARD),
    ("getAccountMembership", DASHBOARD),
    ("createAccountMembership", DASHBOARD),
    ("updateAccountMembership", DASHBOARD),
    ("deleteAccountMembership", DASHBOARD),
    ("listAccountInstallations", DASHBOARD),
    ("updateAccountInstallation", DASHBOARD),
    ("revokeAccountInstallation", DASHBOARD),
];

/// Operations a hand written command calls.
pub const HAND_WRITTEN: &[(&str, &str)] = &[("listAccounts", "accounts list"), ("getAccount", "accounts get")];
