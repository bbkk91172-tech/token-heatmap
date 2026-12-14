//! A dedicated preference record and a read-only, daily view of model usage.
//! Reprice tokens from the local catalog: imported proxy fees can include markups.
use super::{
    effective_model_sql, effective_usage_log_filter_for_range, fresh_input_sql, lookup_model_pricing,
    statistics_model_with, ModelPricing, PricingCatalog,
};
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::pricing::codex_pricing::{adjust_context, LONG_CONTEXT_THRESHOLD};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const KEY: &str = "subscriptions.v1";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    id: String,
    brand: String,
    vendor: String,
    name: String,
    start: NaiveDate,
    months: u32,
    currency: String,
    amount_cents: Option<u64>,
    models: Vec<String>,
    prefixes: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionDay {
    date: String,
    model: String,
    requests: u64,
    tokens: u64,
    // Null distinguishes a missing price from a real zero.
    usd: Option<String>,
}

impl Database {
    pub fn subscriptions(&self) -> Result<Vec<Subscription>, AppError> {
        match self.get_setting(KEY)? {
            None => Ok(Vec::new()),
            Some(raw) => Ok(serde_json::from_str(&raw)?),
        }
    }

    pub fn save_subscriptions(&self, plans: &[Subscription]) -> Result<(), AppError> {
        let mut ids = HashSet::new();
        for plan in plans {
            if plan.id.is_empty()
                || !ids.insert(&plan.id)
                || plan.name.trim().is_empty()
                || !matches!(plan.currency.as_str(), "USD" | "CNY")
                || plan.months == 0
                || plan
                    .start
                    .checked_add_months(chrono::Months::new(plan.months))
                    .is_none()
                || !matches!(
                    plan.brand.as_str(),
                    "gpt" | "gemini" | "claude" | "glm" | "kimi" | "custom"
                )
                || (plan.brand == "custom"
                    && (plan.vendor.trim().is_empty()
                        || plan
                            .models
                            .iter()
                            .chain(&plan.prefixes)
                            .all(|s| s.trim().is_empty())))
                || plan
                    .models
                    .iter()
                    .chain(&plan.prefixes)
                    .any(|s| s.trim().is_empty())
            {
                return Err(AppError::InvalidInput(
                    "请检查订阅名称、日期和模型规则".into(),
                ));
            }
        }
        self.set_setting(KEY, &serde_json::to_string(plans)?)
    }

    pub fn subscription_usage(&self) -> Result<Vec<SubscriptionDay>, AppError> {
        let conn = lock_conn!(self.conn);
        let detail_filter = effective_usage_log_filter_for_range(&conn, "l", None, None)?;
        // Keep distinct price tiers separate until after aggregation. Daily archives
        // contain no per-request context or priority marker, so use standard rates.
        let sql = format!(
            "SELECT date(l.created_at, 'unixepoch', 'localtime') AS day, {model},
                    l.app_type='codex' AND l.input_tokens > {LONG_CONTEXT_THRESHOLD},
                    l.app_type='codex' AND l.data_source='codex_session' AND CAST(l.cost_multiplier AS REAL)=2,
                    COUNT(*), COALESCE(SUM({input}), 0), COALESCE(SUM(l.output_tokens), 0),
                    COALESCE(SUM(l.cache_read_tokens), 0), COALESCE(SUM(l.cache_creation_tokens), 0)
             FROM proxy_request_logs l
             WHERE {detail_filter}
             GROUP BY 1,2,3,4
             UNION ALL
             SELECT r.date, {archive_model}, 0, 0, COALESCE(SUM(r.request_count), 0),
                    COALESCE(SUM({archive_input}), 0), COALESCE(SUM(r.output_tokens), 0),
                    COALESCE(SUM(r.cache_read_tokens), 0), COALESCE(SUM(r.cache_creation_tokens), 0)
             FROM usage_daily_rollups r GROUP BY 1,2",
            model = effective_model_sql("l"),
            input = fresh_input_sql("l"),
            archive_model = effective_model_sql("r"),
            archive_input = fresh_input_sql("r")
        );
        let catalog = PricingCatalog::load(&conn)?;
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        let mut result = vec![];
        let mut models = HashMap::new();
        while let Some(row) = rows.next()? {
            let raw: String = row.get(1)?;
            let (name, price) = match models.entry(raw.clone()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let price = lookup_model_pricing(&catalog, &raw)?
                        .and_then(|(i, o, r, w)| ModelPricing::from_strings(&i, &o, &r, &w).ok());
                    entry.insert((statistics_model_with(&catalog, &raw)?, price))
                }
            };
            let long: bool = row.get(2)?;
            let fast: bool = row.get(3)?;
            let requests = row.get::<_, i64>(4)?.max(0) as u64;
            let input = row.get::<_, i64>(5)?.max(0) as u64;
            let output = row.get::<_, i64>(6)?.max(0) as u64;
            let read = row.get::<_, i64>(7)?.max(0) as u64;
            let write = row.get::<_, i64>(8)?.max(0) as u64;
            let usd = price.clone().map(|mut p| {
                if long {
                    adjust_context(&mut p, "codex", &raw, LONG_CONTEXT_THRESHOLD + 1);
                }
                let sum = Decimal::from(input) * p.input_cost_per_million
                    + Decimal::from(output) * p.output_cost_per_million
                    + Decimal::from(read) * p.cache_read_cost_per_million
                    + Decimal::from(write) * p.cache_creation_cost_per_million;
                let multiplier = if fast { Decimal::TWO } else { Decimal::ONE };
                (sum * multiplier / Decimal::from(1_000_000))
                    .normalize()
                    .to_string()
            });
            result.push(SubscriptionDay {
                date: row.get(0)?,
                model: name.clone(),
                requests,
                tokens: input + output + read + write,
                usd,
            });
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_optional_price_and_rejects_invalid_edits_atomically() {
        let db = Database::memory().unwrap();
        assert!(db.subscriptions().unwrap().is_empty());
        let mut plans: Vec<Subscription> = serde_json::from_str(
            r#"[{
            "id":"1","brand":"gpt","vendor":"","name":"Plus","start":"2026-01-31",
            "months":3,"currency":"CNY","amountCents":null,"models":[],"prefixes":[]
        }]"#,
        )
        .unwrap();
        db.save_subscriptions(&plans).unwrap();
        assert_eq!(db.subscriptions().unwrap()[0].amount_cents, None);
        plans[0].amount_cents = Some(0);
        db.save_subscriptions(&plans).unwrap();
        plans[0].months = 0;
        assert!(db.save_subscriptions(&plans).is_err());
        assert_eq!(db.subscriptions().unwrap()[0].amount_cents, Some(0));
        db.save_subscriptions(&[]).unwrap();
        assert!(db.subscriptions().unwrap().is_empty());
    }

    #[test]
    fn prices_cache_once_and_ignores_proxy_fees_for_live_and_archived_usage() {
        let db = Database::memory().unwrap();
        db.conn.lock().unwrap().execute_batch("
            INSERT OR REPLACE INTO model_pricing
            (model_id,display_name,input_cost_per_million,output_cost_per_million,
             cache_read_cost_per_million,cache_creation_cost_per_million)
            VALUES ('gpt-test-demo','demo','2','10','1','3');
            INSERT INTO proxy_request_logs
            (request_id,provider_id,app_type,model,input_tokens,output_tokens,cache_read_tokens,
             cache_creation_tokens,input_token_semantics,total_cost_usd,latency_ms,status_code,created_at)
            VALUES ('a','p','codex','gpt-test-demo',100,20,50,10,1,'500',1,200,1755555555),
                   ('b','p','pi','not-priced-here',3,2,0,0,2,'700',1,200,1755555555);
            INSERT INTO usage_daily_rollups
            (date,provider_id,app_type,model,input_tokens,output_tokens,request_count,total_cost_usd)
            VALUES ('2025-01-04','p','claude','gpt-test-demo',1000000,500000,4,'1200');
        ").unwrap();
        let rows = db.subscription_usage().unwrap();
        let live = rows.iter().find(|r| r.tokens == 120).unwrap();
        assert_eq!(live.usd.as_deref(), Some("0.00036"));
        assert!(rows.iter().find(|r| r.tokens == 5).unwrap().usd.is_none());
        let old = rows.iter().find(|r| r.date == "2025-01-04").unwrap();
        assert_eq!((old.requests, old.usd.as_deref()), (4, Some("7")));
    }

    #[test]
    fn deduplicates_overlapping_proxy_and_session_logs() {
        let db = Database::memory().unwrap();
        db.conn.lock().unwrap().execute_batch("
            INSERT OR REPLACE INTO model_pricing
            (model_id,display_name,input_cost_per_million,output_cost_per_million,
             cache_read_cost_per_million,cache_creation_cost_per_million)
            VALUES ('gpt-dedup-demo','demo','2','10','1','3');
            INSERT INTO proxy_request_logs
            (request_id,provider_id,app_type,model,input_tokens,output_tokens,cache_read_tokens,
             cache_creation_tokens,input_token_semantics,total_cost_usd,latency_ms,status_code,created_at,data_source)
            VALUES ('proxy-1','p','codex','gpt-dedup-demo',1000,500,0,0,2,'1',1,200,1755555555,'proxy'),
                   ('sess-1','p','codex','gpt-dedup-demo',1000,500,0,0,2,'1',1,200,1755555560,'codex_session');
        ").unwrap();
        let rows = db.subscription_usage().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].requests, 1);
        assert_eq!(rows[0].tokens, 1500);
    }
}
