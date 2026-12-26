//! Use the same ledger keys as the desktop client. Only English game
//! labels are OCR alternatives here. Chinese correction aliases are not
//! independent evidence for a toast.
use petit_hud::CatchReader;
use petit_task::FishSpecies;

pub fn catch_reader(keys: &str) -> Option<CatchReader> {
    let names = FishSpecies::all()
        .iter()
        .map(|fish| (fish.name, fish.aliases().filter(|name| name.is_ascii())));
    CatchReader::with_species(names, keys)
}
