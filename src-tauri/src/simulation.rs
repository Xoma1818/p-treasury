use budget_core::free_money::simulation::{simulate, Simulation, SimulationInput};
use budget_core::time;
use tauri::State;

use crate::{commands::with_db, AppState};

#[tauri::command(async)]
pub fn simulate_days(state: State<AppState>, input: SimulationInput) -> Result<Simulation, String> {
    with_db(&state, |db| {
        simulate(db.conn(), &time::today_local(), &input)
    })
}
