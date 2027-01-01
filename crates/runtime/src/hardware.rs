//! The signing key establishes device authority. Hardware changes are evidence
//! about the execution environment only. Host-specific identifiers are keyed
//! before reaching persistence and omitted from dashboard and project events.
use super::*;
use kithrail_identity::Identity;
use std::collections::BTreeSet;
use sysinfo::{CpuRefreshKind, Gpus, Networks, Product, System};

const KEY: &str = "machine/profile/v1";

/// Bind local screening to the current hardware without exposing identifiers.
pub(super) fn screening_context(db: &Store) -> Result<Id> {
    let profile = db
        .local::<Machine>(KEY)?
        .context("Review this computer's hardware first")?;
    Ok(digest(&("private-screening-context/v1", profile)))
}

#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Accelerator {
    vendor: String,
    model: String,
    memory_mib: Option<u64>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Inventory {
    architecture: String,
    vendor: String,
    model: String,
    physical: Option<usize>,
    logical: usize,
    ram_mib: u64,
    graphics: Option<Vec<Accelerator>>,
    system_seal: Option<Id>,
    interface_seal: Option<Id>,
    volume_seal: Option<Id>,
}

fn normalized(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect()
}

fn private_host(device: &Identity) -> Option<Id> {
    let source = Product::uuid().ok();
    if let Some(uuid) = source
        .as_deref()
        .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())
        && !uuid.is_nil()
        && uuid.as_u128() != u128::MAX
    {
        return Some(device.local_commitment("host/product/v1", &uuid));
    }
    // Most unprivileged Linux users cannot read the firmware UUID. The
    // installation ID is a secondary change signal, never a login secret.
    #[cfg(target_os = "linux")]
    if let Ok(id) = std::fs::read_to_string("/etc/machine-id")
        && let Ok(id) = uuid::Uuid::parse_str(id.trim())
        && !id.is_nil()
        && id.as_u128() != u128::MAX
    {
        return Some(device.local_commitment("host/installation/v1", &id));
    }
    None
}

fn interface_seal(device: &Identity) -> Option<Id> {
    let list = Networks::new_with_refreshed_list().ok()?;
    let mut ids = BTreeSet::new();
    for (name, entry) in &list {
        let speed_independent = entry.mac_address().0;
        // Ignore multicast, locally administered (including randomized),
        // loopback, virtual and absent addresses wherever detectable.
        if speed_independent[0] & 3 != 0 || speed_independent == [0; 6] {
            continue;
        }
        if !name.to_str().is_some_and(hardware_interface) {
            continue;
        }
        ids.insert(device.local_commitment("host/interface/v1", &speed_independent));
    }
    (!ids.is_empty()).then(|| device.local_commitment("host/adapters/v1", &ids))
}

#[cfg(target_os = "linux")]
fn hardware_interface(name: &str) -> bool {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        || name == "."
        || name == ".."
    {
        return false;
    }
    let folder = std::path::Path::new("/sys/class/net").join(name);
    folder.join("device").exists()
        && std::fs::read_to_string(folder.join("addr_assign_type")).is_ok_and(|v| v.trim() == "0")
}

#[cfg(target_os = "macos")]
fn hardware_interface(name: &str) -> bool {
    name.strip_prefix("en")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn hardware_interface(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase();
    !["loopback", "tunnel", "virtual", "hyper-v", "bluetooth"]
        .iter()
        .any(|s| normalized.contains(s))
}

#[cfg(target_os = "linux")]
fn volume_id() -> Option<[u8; 16]> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let root = std::fs::metadata("/").ok()?.dev();
    for entry in std::fs::read_dir("/dev/disk/by-uuid").ok()?.flatten() {
        let Ok(meta) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_block_device()
            && meta.rdev() == root
            && let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
        {
            return Some(*id.as_bytes());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn volume_id() -> Option<[u8; 16]> {
    let mut attributes = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: 0,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buffer = [0u32; 5];
    // SAFETY: getattrlist writes at most the supplied aligned buffer size.
    // The only requested attribute is the 16-byte UUID following its u32 header.
    let status = unsafe {
        libc::getattrlist(
            c"/".as_ptr(),
            std::ptr::from_mut(&mut attributes).cast(),
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer),
            0,
        )
    };
    if status != 0 || buffer[0] != 20 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (dest, src) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(&buffer[1..]) {
        dest.copy_from_slice(&src.to_ne_bytes());
    }
    Some(bytes)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn volume_id() -> Option<[u8; 16]> {
    None
}

fn volume_seal(device: &Identity) -> Option<Id> {
    let id = volume_id()?;
    (id != [0; 16]).then(|| device.local_commitment("host/volume/v1", &id))
}

impl Inventory {
    fn current(device: &Identity, track_volume: bool) -> Self {
        let mut system = System::new().ok();
        if let Some(s) = &mut system {
            s.refresh_memory();
            s.refresh_cpu_list(CpuRefreshKind::nothing());
        }
        let cpu = system.as_ref().and_then(|s| s.cpus().first());
        let graphics = Gpus::new_with_refreshed_list().ok().map(|list| {
            let mut entries = Vec::new();
            for gpu in &list {
                entries.push(Accelerator {
                    vendor: normalized(gpu.vendor().unwrap_or_default()),
                    model: normalized(gpu.model().unwrap_or_default()),
                    memory_mib: gpu.total_memory().map(|n| n / 1048576).filter(|n| *n > 0),
                });
            }
            entries.sort();
            entries
        });
        Self {
            architecture: std::env::consts::ARCH.into(),
            vendor: cpu.map(|c| normalized(c.vendor_id())).unwrap_or_default(),
            model: cpu.map(|c| normalized(c.brand())).unwrap_or_default(),
            physical: System::physical_core_count().ok(),
            logical: system.as_ref().map_or(0, |s| s.cpus().len()),
            ram_mib: system.as_ref().map_or(0, |s| s.total_memory() / 1048576),
            graphics,
            system_seal: private_host(device),
            interface_seal: interface_seal(device),
            volume_seal: track_volume.then(|| volume_seal(device)).flatten(),
        }
    }
    fn changes(&self, new: &Self) -> Vec<String> {
        let mut changes = vec![];
        if self.system_seal != new.system_seal {
            changes.push("device anchor".into());
        }
        if (&self.vendor, &self.model, &self.architecture)
            != (&new.vendor, &new.model, &new.architecture)
        {
            changes.push("processor".into());
        }
        if (self.logical, self.physical) != (new.logical, new.physical) {
            changes.push("processor capacity".into());
        }
        if self.ram_mib != new.ram_mib {
            changes.push("memory".into());
        }
        if self.graphics != new.graphics {
            changes.push("accelerators".into());
        }
        if self.interface_seal != new.interface_seal {
            changes.push("network adapters".into());
        }
        if self.volume_seal != new.volume_seal {
            changes.push("storage".into());
        }
        changes
    }

    fn host_changed(&self, new: &Self) -> bool {
        self.architecture != new.architecture
            || self.model != new.model
            || self.vendor != new.vendor
            || self.system_seal != new.system_seal
    }

    fn graphics_changed(&self, new: &Self) -> bool {
        // RAM size belongs to the host on unified-memory systems. A changed
        // memory reading alone cannot make every local agent a new worker.
        let models = |g: &Option<Vec<Accelerator>>| {
            g.as_ref().map(|v| {
                v.iter()
                    .map(|a| (a.vendor.clone(), a.model.clone()))
                    .collect::<Vec<_>>()
            })
        };
        models(&self.graphics) != models(&new.graphics)
    }
}

// Descriptive labels for 64^4 combinations. They are a display aid only.
// Existing profiles keep their saved label. Authority uses the full key.
const NAME_WORDS: [[&str; 64]; 4] = [
    [
        "Amber",
        "Azure",
        "Coral",
        "Silver",
        "Copper",
        "Cobalt",
        "Crimson",
        "Ivory",
        "Jade",
        "Violet",
        "Indigo",
        "Honey",
        "Pearl",
        "Scarlet",
        "Golden",
        "Teal",
        "Apricot",
        "Aqua",
        "Auburn",
        "Beige",
        "Berry",
        "Blue",
        "Bronze",
        "Burgundy",
        "Caramel",
        "Cherry",
        "Citron",
        "Cocoa",
        "Dusk",
        "Ebony",
        "Emerald",
        "Garnet",
        "Graphite",
        "Green",
        "Grey",
        "Lavender",
        "Lemon",
        "Lilac",
        "Lime",
        "Maroon",
        "Mint",
        "Navy",
        "Ochre",
        "Olive",
        "Orange",
        "Orchid",
        "Peach",
        "Plum",
        "Quartz",
        "Rose",
        "Ruby",
        "Rust",
        "Sable",
        "Sage",
        "Sand",
        "Sapphire",
        "Slate",
        "Snow",
        "Tangerine",
        "Tawny",
        "Turquoise",
        "Umber",
        "White",
        "Yellow",
    ],
    [
        "Cedar", "Maple", "Willow", "Linden", "Birch", "Alder", "Aspen", "Oak", "Spruce",
        "Cypress", "Hazel", "Laurel", "Elm", "Juniper", "Pine", "Walnut", "Acacia", "Agave",
        "Almond", "Bamboo", "Beech", "Clover", "Cotton", "Dahlia", "Daisy", "Dogwood", "Fern",
        "Fig", "Fir", "Flax", "Heath", "Holly", "Iris", "Ivy", "Jasmine", "Kelp", "Larch", "Lotus",
        "Magnolia", "Moss", "Myrtle", "Nettle", "Palm", "Peony", "Poplar", "Poppy", "Reed",
        "Rowan", "Rye", "Sequoia", "Sorrel", "Sumac", "Sycamore", "Thistle", "Tulip", "Wheat",
        "Yarrow", "Yew", "Basil", "Heather", "Marigold", "Mulberry", "Pinecone", "Tamarack",
    ],
    [
        "River", "Meadow", "Glade", "Bluff", "Peak", "Forest", "Creek", "Marsh", "Summit", "Grove",
        "Delta", "Ridge", "Cliff", "Lagoon", "Valley", "Coast", "Atoll", "Basin", "Bay", "Beach",
        "Brook", "Canyon", "Cape", "Cave", "Channel", "Cove", "Crater", "Crest", "Desert", "Dune",
        "Field", "Fjord", "Garden", "Glacier", "Glen", "Gulf", "Harbor", "Hill", "Hollow",
        "Island", "Lake", "Mesa", "Moor", "Orchard", "Park", "Pass", "Plain", "Pond", "Prairie",
        "Ravine", "Reef", "Rock", "Shore", "Slope", "Sound", "Spring", "Steppe", "Stream",
        "Terrace", "Trail", "Tundra", "Vista", "Wetland", "Woods",
    ],
    [
        "Finch",
        "Robin",
        "Lynx",
        "Otter",
        "Fox",
        "Owl",
        "Heron",
        "Wren",
        "Hawk",
        "Badger",
        "Thrush",
        "Lark",
        "Raven",
        "Crane",
        "Wolf",
        "Swift",
        "Antelope",
        "Bat",
        "Bear",
        "Bee",
        "Bison",
        "Butterfly",
        "Camel",
        "Cat",
        "Cheetah",
        "Deer",
        "Dolphin",
        "Dove",
        "Dragonfly",
        "Duck",
        "Eagle",
        "Elk",
        "Falcon",
        "Frog",
        "Gecko",
        "Goose",
        "Hare",
        "Horse",
        "Ibex",
        "Jay",
        "Kite",
        "Koala",
        "Lemur",
        "Lion",
        "Mink",
        "Moose",
        "Mouse",
        "Newt",
        "Orca",
        "Panda",
        "Parrot",
        "Penguin",
        "Puma",
        "Rabbit",
        "Seal",
        "Shark",
        "Sparrow",
        "Stag",
        "Stork",
        "Swan",
        "Tiger",
        "Trout",
        "Turtle",
        "Whale",
    ],
];

fn four_words(key: &str) -> String {
    let hash = blake3::hash(key.as_bytes());
    NAME_WORDS
        .iter()
        .zip(hash.as_bytes())
        .map(|(words, b)| words[usize::from(*b & 63)])
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Machine {
    device: Id,
    node: Id,
    name: String,
    facts: Inventory,
    accelerator: Id,
    changed_at: u64,
    changes: Vec<String>,
    review: bool,
    track_volume: bool,
}

impl Machine {
    pub(super) fn matches(&self, db: &Store) -> Result<bool> {
        Ok(self.device == db.identity().id()
            && db
                .local::<Machine>(KEY)?
                .is_some_and(|m| digest(&m) == digest(self)))
    }
    pub fn review_required(&self) -> bool {
        self.review
    }
    pub(super) fn node(&self) -> &str {
        &self.node
    }
    pub(super) fn accelerator(&self) -> &str {
        &self.accelerator
    }

    fn status(&self) -> Value {
        json!({
            "id":self.node,"name":self.name,"review_required":self.review,"changed_at":self.changed_at,
            "changes":self.changes,"expected":digest(&("approve-machine/v1",self)),
            "architecture":self.facts.architecture,"vendor":self.facts.vendor,"cpu":self.facts.model,
            "physical":self.facts.physical,"logical":self.facts.logical,"memory_mib":self.facts.ram_mib,
            "graphics":self.facts.graphics,"device_signal":self.facts.system_seal.is_some(),
            "adapter_signal":self.facts.interface_seal.is_some(),"track_volume":self.track_volume,
            "storage_signal":self.facts.volume_seal.is_some()
        })
    }
}

fn reconcile(db: &Store, old: Option<Machine>, observed: Inventory, at: u64) -> Result<Machine> {
    let device = db.identity();
    let Some(mut saved) = old else {
        let node = device.id();
        let created = Machine {
            name: four_words(&node),
            accelerator: node.clone(),
            device: node.clone(),
            node,
            facts: observed,
            changed_at: at,
            changes: vec![],
            review: false,
            track_volume: false,
        };
        db.set_local(KEY, &created)?;
        return Ok(created);
    };
    ensure!(
        saved.device == device.id(),
        "hardware record belongs to a different device"
    );
    let changes = saved.facts.changes(&observed);
    if changes.is_empty() {
        return Ok(saved);
    }
    let replaced = saved.facts.host_changed(&observed);
    if replaced || saved.facts.graphics_changed(&observed) {
        saved.accelerator = digest(&("new-accelerator/v1", &saved.accelerator, id()));
    }
    if replaced {
        saved.node = digest(&("replacement/v1", &saved.node, id()));
        saved.name = four_words(&saved.node);
        saved.review = true;
    }
    saved.facts = observed;
    saved.changes = changes;
    saved.changed_at = at;
    db.record_hardware_change(KEY, &saved, replaced)?;
    Ok(saved)
}

impl Runtime {
    pub fn prepare_machine(db: &Store) -> Result<Machine> {
        let prior: Option<Machine> = db.local(KEY)?;
        let volume = prior.as_ref().is_some_and(|m| m.track_volume);
        let observed = Inventory::current(db.identity(), volume);
        reconcile(db, prior, observed, now())
    }
    pub(super) fn machine_status(&self) -> Value {
        self.machine.lock().status()
    }

    pub(super) fn update_machine(&self, expected: &str, storage: Option<bool>) -> Result<Value> {
        let mut current = self.machine.lock();
        ensure!(
            current.status()["expected"] == expected,
            "hardware changed. Reopen device details"
        );
        let mut next = current.clone();
        match storage {
            Some(use_disk) => {
                ensure!(
                    !next.review,
                    "confirm the replacement before changing storage tracking"
                );
                next.facts.volume_seal = if use_disk {
                    Some(
                        volume_seal(self.db.identity())
                            .context("storage UUID unavailable on this host")?,
                    )
                } else {
                    None
                };
                next.track_volume = use_disk;
            }
            None => {
                ensure!(next.review, "no replacement requires confirmation");
                next.review = false;
            }
        }
        self.db.set_local(KEY, &next)?;
        *current = next;
        self.bump("");
        Ok(current.status())
    }
}
