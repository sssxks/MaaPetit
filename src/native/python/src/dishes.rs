use pyo3::{exceptions::PyValueError, prelude::*};
use std::collections::{BTreeMap, BTreeSet};

#[pyfunction]
fn dish_checks(
    stock: Vec<(usize, u32, usize)>,
    sell: BTreeMap<String, Vec<usize>>,
    reserve: u64,
) -> PyResult<BTreeMap<usize, BTreeSet<usize>>> {
    let stock = stock
        .into_iter()
        .map(|(slot, stamina, count)| petit_task::DishStock {
            slot,
            stamina,
            count,
        });
    petit_task::dish_checks(stock, &sell, reserve).map_err(PyValueError::new_err)
}

#[pyfunction]
fn verify_prices(
    prices: Vec<u32>,
    count: usize,
    total: u64,
    expected: Option<Vec<u32>>,
) -> PyResult<()> {
    petit_task::verify_prices(&prices, count, total, expected.as_deref())
        .map_err(PyValueError::new_err)
}

#[pyfunction]
fn dish_amount(prices: Vec<u32>, keep: BTreeSet<usize>) -> (usize, u64) {
    petit_task::dish_amount(&prices, &keep)
}

#[pyfunction]
fn dish_stamina(text: &str) -> Option<u32> {
    petit_hud::dish_stamina(text)
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(dish_stamina, m)?)?;
    m.add_function(wrap_pyfunction!(dish_checks, m)?)?;
    m.add_function(wrap_pyfunction!(verify_prices, m)?)?;
    m.add_function(wrap_pyfunction!(dish_amount, m)?)
}
