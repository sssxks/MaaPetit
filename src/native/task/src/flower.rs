use petit_flower::{
    INVALID_LAYOUT, INVALID_TERRAIN, Target,
    inventory::{self, Inventory},
    plan::{self, Checkpoint, INVALID_CONFIRMED, INVALID_PENDING, INVALID_RESERVE},
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const MAX_SIDE: usize = 15;
const INVALID_PROGRESS: &str = "无法读取上次摆放进度，请核对地图。";

#[derive(Debug)]
pub struct Plan {
    pub targets: Vec<Target>,
    pub required: Vec<(String, u64)>,
    pub confirmed: Vec<usize>,
    pub stock: Option<Vec<(String, u64)>>,
    pub card: Option<usize>,
}

fn index(value: &Value) -> Option<usize> {
    value.as_u64()?.try_into().ok()
}

fn checkpoint(params: &Value, saved: &Value) -> Result<Checkpoint, &'static str> {
    if saved.is_null() {
        return Ok(Checkpoint::Missing);
    }
    if !saved.is_object() {
        return Err(INVALID_PROGRESS);
    }
    let layout = json!({
        "rows":params["rows"],"cols":params["cols"],
        "cells":params["cells"],"obstacles":params["obstacles"],
    });
    let done = &saved["confirmed"];
    let pending = &saved["pending"];
    if saved["layout"] != layout {
        let unfinished =
            !pending.is_null() || !(done.is_null() || done.as_array().is_some_and(Vec::is_empty));
        return Ok(Checkpoint::OtherLayout { unfinished });
    }
    let confirmed = done
        .as_array()
        .ok_or(INVALID_CONFIRMED)?
        .iter()
        .map(index)
        .collect::<Option<Vec<_>>>()
        .ok_or(INVALID_CONFIRMED)?;
    let pending = if pending.is_null() {
        None
    } else {
        Some(index(pending).ok_or(INVALID_PENDING)?)
    };
    Ok(Checkpoint::Current { confirmed, pending })
}

fn layout(params: &Value, names: &HashSet<String>) -> Result<(usize, Vec<Target>), String> {
    let rows = index(&params["rows"]).ok_or(INVALID_LAYOUT)?;
    let cols = index(&params["cols"]).ok_or(INVALID_LAYOUT)?;
    if rows.max(cols) > MAX_SIDE {
        return Err(format!(
            "当前阵型为 {rows}×{cols}，自动摆阵最多支持 {MAX_SIDE}×{MAX_SIDE}。请将行数和列数都调到 {MAX_SIDE} 以内。"
        ));
    }
    let cells = params["cells"].as_array().ok_or(INVALID_LAYOUT)?;
    if cells.len() != rows * cols {
        return Err(INVALID_LAYOUT.into());
    }
    let cells = cells
        .iter()
        .map(|v| match v {
            Value::Null => Ok(None),
            Value::String(s) => Ok(Some(s.clone())),
            _ => Err(INVALID_LAYOUT),
        })
        .collect::<Result<_, _>>()?;
    let obstacles = match params.get("obstacles") {
        None => vec![],
        Some(Value::Array(mask)) => mask
            .iter()
            .map(|v| match v {
                Value::Bool(b) => Ok(*b),
                Value::Number(n) => Ok(n.as_f64() != Some(0.)),
                Value::Null => Ok(false),
                _ => Err(INVALID_TERRAIN),
            })
            .collect::<Result<_, _>>()?,
        _ => return Err(INVALID_TERRAIN.into()),
    };
    Ok((
        cols,
        petit_flower::targets(rows, cols, cells, names, &obstacles)?,
    ))
}

fn totals(value: Value, required: Option<&[(String, u64)]>) -> Result<Vec<(String, u64)>, String> {
    let readings: Vec<(String, bool, Option<u32>)> =
        serde_json::from_value(value).map_err(|_| "花卉库存数据无效。")?;
    let mut inventory = Inventory::new(required);
    for (name, bud, count) in readings {
        inventory.observe(name, bud, count)?;
    }
    Ok(inventory
        .totals()?
        .into_iter()
        .map(|(name, n)| (name.to_owned(), n))
        .collect())
}

/// A scan can span overlapping pages. Only colors whose visible stages are
/// all readable may replace a previous count.
pub fn stock(input: &[u8]) -> Result<Value, String> {
    let value = serde_json::from_slice(input).map_err(|_| "花卉库存数据无效。")?;
    Ok(json!({"stock":totals(value,None)?}))
}

/// The envelope contains the existing CustomAction params, the vision atlas's
/// names and (when tracking) the previous flower_progress.json snapshot.
pub fn prepare(input: &[u8]) -> Result<Plan, String> {
    let mut request: Value = serde_json::from_slice(input).map_err(|_| INVALID_LAYOUT)?;
    let names: HashSet<String> =
        serde_json::from_value(request.get_mut("names").ok_or(INVALID_LAYOUT)?.take())
            .map_err(|_| INVALID_LAYOUT)?;
    let params = &request["params"];
    let (cols, mut targets) = layout(params, &names)?;
    let resume = params["resume"] == true;
    let restart = params["restart"] == true;
    let track = params["track"] == true;
    if (resume || restart) && !track {
        return Err("恢复或清场重摆需要启用进度记录。".into());
    }
    if resume && restart {
        return Err("恢复与清场重摆不能同时启用。".into());
    }
    let reserve: HashMap<String, u8> = match params.get("reserve") {
        None => HashMap::new(),
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| INVALID_RESERVE)?,
    };
    let mut confirmed = vec![];
    if track && !restart {
        let saved = checkpoint(params, &request["saved"])?;
        let progress = plan::recover(targets, cols, saved, resume)?;
        confirmed = progress.confirmed;
        targets = progress.remaining;
    }
    let required: Vec<_> = plan::requirements(&targets, &reserve)?
        .into_iter()
        .map(|(name, n)| (name.to_owned(), n))
        .collect();
    let stock = request
        .get_mut("inventory")
        .map(|value| totals(value.take(), Some(&required)))
        .transpose()?;
    let card = match request.get_mut("page") {
        None => None,
        Some(_) if stock.is_none() => return Err("选取花卡前需要核对整阵库存。".into()),
        Some(value) => {
            let page: Vec<(String, Option<u32>)> =
                serde_json::from_value(value.take()).map_err(|_| "花卡数据无效。")?;
            inventory::select(required.iter().map(|(name, _)| name.as_str()), &page)
        }
    };
    Ok(Plan {
        targets,
        required,
        confirmed,
        stock,
        card,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_is_checked_before_selecting_a_visible_color() {
        let mut input = json!({
            "params":{"rows":1,"cols":3,"cells":["白","蓝","白"],"reserve":{"白":1}},
            "names":["白","蓝"],
            "page":[["蓝",2],["白",null]]
        });
        let run = |input: &Value| prepare(&serde_json::to_vec(input).unwrap());
        assert!(run(&input).unwrap_err().contains("核对整阵库存"));
        input["inventory"] = json!([["白", true, 2], ["白", true, 2], ["蓝", false, 2]]);
        assert!(run(&input).unwrap_err().contains("缺 1 株"));
        input["inventory"]
            .as_array_mut()
            .unwrap()
            .push(json!(["白", false, 1]));
        let plan = run(&input).unwrap();
        assert_eq!(plan.card, Some(0));
        assert_eq!(
            plan.stock.unwrap(),
            [("白".to_string(), 3), ("蓝".to_string(), 2)]
        );
    }
}
