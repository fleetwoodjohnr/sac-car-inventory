//! NHTSA recalls and 5-Star safety ratings (https://api.nhtsa.gov) for a vehicle's year, make and
//! model. Recalls are listed per model, not per VIN: whether this car's were repaired needs its
//! VIN at nhtsa.gov/recalls. NHTSA's answers are kept whole in `vehicle_nhtsa`.

use crate::db;
use crate::error::{AppError, AppResult};
use crate::http::{Auth, Body};
use crate::state::Core;
use crate::sync::Outcome;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::sync::Arc;

const WHO: &str = "NHTSA";
/// Ratings are per body style and drive (a pickup can have a dozen); the first few are plenty.
const MAX_VARIANTS: usize = 8;

fn url(base: &str, segments: &[&str]) -> AppResult<reqwest::Url> {
    let mut u = reqwest::Url::parse(base).map_err(|e| AppError::Other(format!("Bad NHTSA address: {e}")))?;
    u.path_segments_mut().map_err(|_| AppError::Other("Bad NHTSA address".into()))?.pop_if_empty().extend(segments);
    Ok(u)
}

/// Fetch and store the recalls and safety ratings for a vehicle (a sync job).
pub async fn refresh(core: &Arc<Core>, vehicle_id: &str) -> AppResult<Outcome> {
    let Some(v) = core.read(|c| Ok(crate::vehicles::get(c, vehicle_id).ok()))? else {
        return Ok(Outcome::Done("Vehicle no longer exists".into()));
    };
    let Some(year) = v.year.filter(|_| !v.make.is_empty() && !v.model.is_empty()) else {
        return Ok(Outcome::Done("No year, make and model to look up".into()));
    };
    let year = year.to_string();
    let base = &core.endpoints.nhtsa;

    let mut u = url(base, &["recalls", "recallsByVehicle"])?;
    u.query_pairs_mut().append_pair("make", &v.make).append_pair("model", &v.model).append_pair("modelYear", &year);
    let r = core.http.send(u.as_str(), Body::None, Auth::None, Some("application/json"), WHO).await?;
    let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
    // A model NHTSA doesn't know is a 400 with an empty list: no recalls.
    let recalls = match (r.status, &body["results"]) {
        (200 | 400, Value::Array(a)) => a.clone(),
        _ => return Err(AppError::provider(format!("{WHO} answered with an error ({}).", r.status))),
    };

    let variant_ids =
        |j: &Value| -> Vec<i64> { j["Results"].as_array().into_iter().flatten().filter_map(|x| x["VehicleId"].as_i64()).collect() };
    let model_url = |model: &str| url(base, &["SafetyRatings", "modelyear", &year, "make", &v.make, "model", model]);
    let mut ids = variant_ids(&core.http.get_json(model_url(&v.model)?.as_str(), WHO).await?);
    if ids.is_empty() {
        // Some models are rated by body ("F-150" is "F-150 SUPER CREW", "F-150 SUPERCAB", …).
        let list = core.http.get_json(url(base, &["SafetyRatings", "modelyear", &year, "make", &v.make])?.as_str(), WHO).await?;
        let prefix = format!("{} ", v.model.to_uppercase());
        let models: Vec<String> = list["Results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["Model"].as_str())
            .filter(|m| m.to_uppercase().starts_with(&prefix))
            .map(String::from)
            .collect();
        for m in models {
            if ids.len() >= MAX_VARIANTS {
                break;
            }
            ids.extend(variant_ids(&core.http.get_json(model_url(&m)?.as_str(), WHO).await?));
        }
    }
    let mut ratings = vec![];
    for id in ids.into_iter().take(MAX_VARIANTS) {
        let j = core.http.get_json(url(base, &["SafetyRatings", "VehicleId", &id.to_string()])?.as_str(), WHO).await?;
        if let Some(r) = j["Results"].get(0) {
            ratings.push(r.clone());
        }
    }
    let msg = format!("{} recall(s), {} safety rating(s)", recalls.len(), ratings.len());
    core.tx(|c| {
        c.execute(
            "INSERT INTO vehicle_nhtsa (vehicle_id, recalls, ratings, fetched_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(vehicle_id) DO UPDATE SET recalls = excluded.recalls, ratings = excluded.ratings, fetched_at = excluded.fetched_at",
            params![vehicle_id, Value::Array(recalls).to_string(), Value::Array(ratings).to_string(), db::now()],
        )?;
        crate::sync::enqueue(c, crate::sync::NHTSA_SHEET, "all")
    })?;
    core.emit("vehicles", Some(vehicle_id));
    Ok(Outcome::Done(msg))
}

/// What was stored for a vehicle: `{recalls, ratings, fetched_at}`.
pub fn stored(conn: &Connection, vehicle_id: &str) -> AppResult<Option<Value>> {
    let row: Option<(String, String, String)> = conn
        .query_row("SELECT recalls, ratings, fetched_at FROM vehicle_nhtsa WHERE vehicle_id = ?1", [vehicle_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    Ok(row.map(|(rec, rat, at)| {
        json!({
            "recalls": serde_json::from_str::<Value>(&rec).unwrap_or(json!([])),
            "ratings": serde_json::from_str::<Value>(&rat).unwrap_or(json!([])),
            "fetched_at": at,
        })
    }))
}

/// For the sheet: (recall count, campaign numbers, overall star ratings).
pub fn summary(stored: &Value) -> (usize, String, String) {
    let recalls = stored["recalls"].as_array().cloned().unwrap_or_default();
    let campaigns: Vec<&str> = recalls.iter().filter_map(|r| r["NHTSACampaignNumber"].as_str()).collect();
    let mut stars: Vec<String> = vec![];
    for r in stored["ratings"].as_array().into_iter().flatten() {
        let s = r["OverallRating"].as_str().unwrap_or("Not Rated").to_string();
        if !stars.contains(&s) {
            stars.push(s);
        }
    }
    (recalls.len(), campaigns.join(", "), stars.join(" / "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fixture(name: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(format!("{}/tests/fixtures/nhtsa/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap())
            .unwrap()
    }

    #[tokio::test]
    async fn stores_recalls_and_ratings_for_the_model() {
        let server = MockServer::start().await;
        let mut core = Core::memory(tempfile::tempdir().unwrap().keep()).unwrap();
        core.endpoints.point_at(&server.uri());
        let core = Arc::new(core);
        Mock::given(method("GET"))
            .and(path("/nhtsa/recalls/recallsByVehicle"))
            .and(query_param("make", "Nissan"))
            .and(query_param("model", "Sentra"))
            .and(query_param("modelYear", "2019"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture("recalls_2019_nissan_sentra.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/nhtsa/SafetyRatings/modelyear/2019/make/Nissan/model/Sentra"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture("variants_2019_nissan_sentra.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/nhtsa/SafetyRatings/VehicleId/13418"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture("rating_13418.json")))
            .mount(&server)
            .await;
        // A model NHTSA doesn't know: 400 with an empty list.
        Mock::given(method("GET"))
            .and(path("/nhtsa/recalls/recallsByVehicle"))
            .and(query_param("model", "Nope"))
            .respond_with(
                ResponseTemplate::new(400).set_body_json(json!({"Count": 0, "Message": "Results returned successfully", "results": []})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/nhtsa/SafetyRatings/modelyear/2019/make/Nissan/model/Nope"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Count": 0, "Results": []})))
            .mount(&server)
            .await;
        // NHTSA rates some models by body: "Nope" is listed as "NOPE CAB".
        Mock::given(method("GET"))
            .and(path("/nhtsa/SafetyRatings/modelyear/2019/make/Nissan"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"Results": [{"Model": "NOPE CAB"}, {"Model": "NOPEX"}, {"Model": "SENTRA"}]})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/nhtsa/SafetyRatings/modelyear/2019/make/Nissan/model/NOPE%20CAB"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture("variants_2019_nissan_sentra.json")))
            .mount(&server)
            .await;
        let who = crate::audit::Actor::system();
        let input = |model: &str| crate::vehicles::Input {
            year: Some(Some(2019)),
            make: Some("Nissan".into()),
            model: Some(model.into()),
            ..Default::default()
        };
        let (a, b, bare) = core
            .tx(|c| {
                Ok((
                    crate::vehicles::create(c, &who, &input("Sentra"))?.id,
                    crate::vehicles::create(c, &who, &input("Nope"))?.id,
                    crate::vehicles::create(c, &who, &crate::vehicles::Input::default())?.id,
                ))
            })
            .unwrap();
        assert!(core.read(|c| db::exists(c, "SELECT 1 FROM sync_jobs WHERE kind = 'nhtsa_safety' AND target_id = ?1", [&a])).unwrap());

        let out = refresh(&core, &a).await.unwrap();
        assert!(
            matches!(out, Outcome::Done(ref m) if m == "2 recall(s), 1 safety rating(s)"),
            "{}",
            match out {
                Outcome::Done(m) | Outcome::Wait(_, m) => m,
            }
        );
        let s = core.read(|c| stored(c, &a)).unwrap().unwrap();
        assert_eq!(s["ratings"][0]["SidePoleCrashRating"], "5", "NHTSA's answer is kept whole");
        assert_eq!(summary(&s), (2, "21V135000, 19V654000".into(), "4".into()));

        assert!(matches!(refresh(&core, &b).await.unwrap(), Outcome::Done(m) if m == "0 recall(s), 1 safety rating(s)"));
        assert!(matches!(refresh(&core, &bare).await.unwrap(), Outcome::Done(m) if m.starts_with("No year")));
        assert!(core.read(|c| stored(c, &bare)).unwrap().is_none());
    }

    /// Against the real service: `cargo test -p sac-core live_nhtsa -- --ignored`.
    #[tokio::test]
    #[ignore = "calls api.nhtsa.gov"]
    async fn live_nhtsa() {
        let core = Arc::new(Core::memory(tempfile::tempdir().unwrap().keep()).unwrap());
        let who = crate::audit::Actor::system();
        for (year, make, model) in
            [(2019, "Nissan", "Sentra"), (2003, "Honda", "Accord"), (2018, "Ford", "F-150"), (2019, "Nissan", "Nope")]
        {
            let id = core
                .tx(|c| {
                    let i = crate::vehicles::Input {
                        year: Some(Some(year)),
                        make: Some(make.into()),
                        model: Some(model.into()),
                        ..Default::default()
                    };
                    Ok(crate::vehicles::create(c, &who, &i)?.id)
                })
                .unwrap();
            let msg = match refresh(&core, &id).await.unwrap() {
                Outcome::Done(m) | Outcome::Wait(_, m) => m,
            };
            let s = core.read(|c| stored(c, &id)).unwrap().unwrap();
            println!("{year} {make} {model}: {msg}; {:?}", summary(&s));
        }
    }
}
