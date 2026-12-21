//! The private VM's file allowance. Status readers can only inspect the
//! counters. All debits are made by the trusted session, including repeated
//! reads of the same immutable source block.
use super::*;
use std::sync::{Arc, Mutex};

#[derive(Default, Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct TransferStatus {
    pub limit: u64,
    pub used: u64,
    pub source_files: usize,
    pub source_bytes: u64,
    pub last_transfer: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct TransferMeter(Arc<Mutex<TransferStatus>>);

impl TransferMeter {
    pub(super) fn new(limit: u64) -> Self {
        Self(Arc::new(Mutex::new(TransferStatus {
            limit,
            ..Default::default()
        })))
    }
    pub fn status(&self) -> TransferStatus {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn remaining(&self) -> u64 {
        let values = self.status();
        values.limit - values.used
    }
    pub(super) fn charge(&mut self, bytes: u64, source_files: Option<usize>) -> Result<()> {
        let mut status = self.0.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            bytes <= status.limit - status.used,
            "guest transfer allowance exceeded"
        );
        if bytes > 0 {
            status.used += bytes;
            if let Some(files) = source_files {
                status.source_files = files;
                status.source_bytes += bytes;
            }
            status.last_transfer = Some(kithrail_core::now());
        }
        Ok(())
    }
}

impl Serialize for TransferMeter {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.status().serialize(serializer)
    }
}

impl Session {
    /// A read-only local progress indicator. Contains no guest data or paths.
    pub fn transfer_meter(&self) -> TransferMeter {
        self.transfers.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_meter_counts_debits_without_retaining_source_data() -> Result<()> {
        let mut budget = TransferMeter::new(55);
        let display = budget.clone();
        budget.charge(0, None)?;
        assert_eq!(display.status().last_transfer, None);
        budget.charge(12, None)?;
        budget.charge(20, Some(1))?;
        budget.charge(20, Some(1))?;
        budget.charge(3, None)?;
        let last = display.status();
        assert!(last.last_transfer.is_some());
        assert_eq!(
            (last.used, last.source_bytes, last.source_files),
            (55, 40, 1)
        );
        assert_eq!(budget.remaining(), 0);
        assert!(budget.charge(1, Some(2)).is_err());
        assert!(budget.charge(u64::MAX, None).is_err());
        drop(budget);
        assert_eq!(display.status(), last);
        let json = serde_json::to_value(display)?;
        assert_eq!(json["used"], 55);
        assert_eq!(json.as_object().unwrap().len(), 5);
        Ok(())
    }
}
