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

struct DesktopPicker<'py> {
    adapter: Bound<'py, PyAny>,
}

impl<'py> petit_task::ServingPicker for DesktopPicker<'py> {
    type Reading = Bound<'py, PyAny>;
    type Error = PyErr;

    fn queue(&mut self, page: petit_task::ServingPage) -> PyResult<Self::Reading> {
        self.adapter.call_method1("queue", (page.remaining,))
    }
    fn marks(&mut self, _: &[bool], wanted: &[bool]) -> PyResult<()> {
        // Desktop may start with a reduced slider. Its adapter inspects
        // the actual rim of every serving before sending any clicks.
        self.adapter.call_method1("check", (wanted.to_vec(),))?;
        Ok(())
    }
    fn advance(&mut self, page: petit_task::ServingPage) -> PyResult<()> {
        self.adapter
            .call_method1("advance", (page.remaining - page.read,))?;
        Ok(())
    }
    fn dismiss(&mut self) -> PyResult<()> {
        self.adapter.call_method0("dismiss")?;
        Ok(())
    }
    fn collect(&mut self, reading: Self::Reading) -> PyResult<Vec<u32>> {
        reading.call_method0("result")?.extract()
    }
    fn invalid(reason: &'static str) -> PyErr {
        PyValueError::new_err(reason)
    }
}

#[pyfunction]
fn scan_servings(
    adapter: Bound<'_, PyAny>,
    count: usize,
    total: u64,
    keep: BTreeSet<usize>,
    expected: Option<Vec<u32>>,
) -> PyResult<Vec<u32>> {
    petit_task::scan_servings(
        &mut DesktopPicker { adapter },
        petit_task::Paging::Whole,
        count,
        total,
        &keep,
        expected.as_deref(),
    )
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(scan_servings, m)?)?;
    m.add_function(wrap_pyfunction!(dish_stamina, m)?)?;
    m.add_function(wrap_pyfunction!(dish_checks, m)?)?;
    m.add_function(wrap_pyfunction!(verify_prices, m)?)?;
    m.add_function(wrap_pyfunction!(dish_amount, m)?)
}
