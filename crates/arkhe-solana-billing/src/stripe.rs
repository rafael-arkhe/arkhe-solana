use async_stripe::{
    Account, AccountLink, AccountLinkType, AccountType, Client, CreateAccount,
    CreateAccountCapabilities, CreateAccountCapabilitiesCardPayments,
    CreateAccountCapabilitiesTransfers, CreateAccountLink, StripeError,
};
use std::str::FromStr;
use thiserror::Error;

/// Typed errors returned by Stripe Connect billing helpers.
#[derive(Debug, Error)]
pub enum BillingError {
    #[error("invalid Stripe account ID '{account_id}': {reason}")]
    InvalidAccountId { account_id: String, reason: String },

    #[error(transparent)]
    Stripe(#[from] StripeError),
}

pub async fn create_connect_account(
    client: &Client,
    email: &str,
    country: &str,
) -> Result<Account, BillingError> {
    let params = CreateAccount {
        type_: Some(AccountType::Express),
        email: Some(email),
        country: Some(country),
        capabilities: Some(CreateAccountCapabilities {
            transfers: Some(CreateAccountCapabilitiesTransfers {
                requested: Some(true),
            }),
            card_payments: Some(CreateAccountCapabilitiesCardPayments {
                requested: Some(true),
            }),
            ..Default::default()
        }),
        ..Default::default()
    };

    Ok(Account::create(client, params).await?)
}

pub fn parse_account_id(account_id: &str) -> Result<async_stripe::AccountId, BillingError> {
    let suffix = account_id.strip_prefix("acct_").unwrap_or("");
    if suffix.is_empty()
        || !suffix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(BillingError::InvalidAccountId {
            account_id: account_id.to_owned(),
            reason: "expected non-empty Stripe Connect account id with 'acct_' prefix".to_owned(),
        });
    }

    async_stripe::AccountId::from_str(account_id).map_err(|err| BillingError::InvalidAccountId {
        account_id: account_id.to_owned(),
        reason: err.to_string(),
    })
}

pub async fn create_onboarding_link<'a>(
    client: &Client,
    account_id: &'a str,
    refresh_url: &'a str,
    return_url: &'a str,
) -> Result<AccountLink, BillingError> {
    let parsed_account_id = parse_account_id(account_id)?;
    let params = CreateAccountLink {
        account: parsed_account_id,
        type_: AccountLinkType::AccountOnboarding,
        refresh_url: Some(refresh_url),
        return_url: Some(return_url),
        collect: None,
        expand: &[],
        collection_options: None,
    };

    Ok(AccountLink::create(client, params).await?)
}

pub struct OnboardingStatus {
    pub is_complete: bool,
    pub charges_enabled: bool,
    pub payouts_enabled: bool,
    pub currently_due: Option<Vec<String>>,
    pub eventually_due: Option<Vec<String>>,
    pub disabled_reason: Option<String>,
}

pub async fn check_onboarding_status(
    client: &Client,
    account_id: &async_stripe::AccountId,
) -> Result<OnboardingStatus, BillingError> {
    let account = Account::retrieve(client, account_id, &[]).await?;

    Ok(OnboardingStatus {
        is_complete: account.charges_enabled.unwrap_or(false)
            && account.payouts_enabled.unwrap_or(false),
        charges_enabled: account.charges_enabled.unwrap_or(false),
        payouts_enabled: account.payouts_enabled.unwrap_or(false),
        currently_due: account
            .requirements
            .as_ref()
            .and_then(|r| r.currently_due.clone()),
        eventually_due: account
            .requirements
            .as_ref()
            .and_then(|r| r.eventually_due.clone()),
        disabled_reason: account
            .requirements
            .as_ref()
            .and_then(|r| r.disabled_reason.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_account_id_rejects_malformed_ids_without_panicking() {
        let err = parse_account_id("not_a_valid_account").unwrap_err();
        assert!(matches!(err, BillingError::InvalidAccountId { .. }));
    }

    #[test]
    fn parse_account_id_accepts_valid_connect_account_id() {
        let parsed = parse_account_id("acct_1234567890ABCDEF").expect("valid Stripe acct_ ID");
        assert_eq!(parsed.as_str(), "acct_1234567890ABCDEF");
    }

    #[tokio::test]
    async fn create_onboarding_link_rejects_malformed_account_ids_without_panicking() {
        let client = Client::new("sk_test_offline_placeholder");
        for malformed in ["", "   ", "not-an-account", "cus_1234567890", "acct_"] {
            let err = create_onboarding_link(
                &client,
                malformed,
                "https://arkhe.dev/refresh",
                "https://arkhe.dev/return",
            )
            .await
            .expect_err(&format!("expected error for malformed id {malformed:?}"));

            match err {
                BillingError::InvalidAccountId { account_id, reason } => {
                    assert_eq!(account_id, malformed);
                    assert!(!reason.is_empty());
                }
                other => panic!("expected InvalidAccountId for {malformed:?}, got {other:?}"),
            }
        }
    }
}
