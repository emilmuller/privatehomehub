//! What a place costs, so nobody finds out from the invoice.
//!
//! Prices change. They were looked up on [`CHECKED`] and exclude VAT.

use serde::Serialize;

pub const CHECKED: &str = "2026-12-22";

const GB: f64 = 1e9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Currency {
    Usd,
    Eur,
}

#[derive(Clone, Debug, Serialize)]
pub struct Tariff {
    pub id: &'static str,
    pub name: &'static str,
    pub currency: Currency,
    /// Per GB and month. Not used for fixed plans.
    pub storage: f64,
    /// Fixed plans as (GB included, price per month), smallest first.
    pub plans: &'static [(f64, f64)],
    /// The smallest amount of storage that is charged, in GB.
    pub min_storage: f64,
    pub free_storage: f64,
    /// Per 1,000 uploads.
    pub uploads: f64,
    /// Per GB taken out of the storage class, at the cheapest speed.
    pub retrieval: f64,
    /// Per 1,000 bundles taken out, at the cheapest speed.
    pub retrievals: f64,
    /// Per GB downloaded.
    pub download: f64,
    /// GB of free downloads each month.
    pub free_download: f64,
    /// Free downloads each month, as a multiple of what is stored.
    pub free_download_factor: f64,
    /// Per GB and month for a thawed copy.
    pub thawed: f64,
    pub min_days: u32,
    pub usable_as_main: bool,
}

const FREE: Tariff = Tariff {
    id: "home",
    name: "A disk you own",
    currency: Currency::Usd,
    storage: 0.0,
    plans: &[],
    min_storage: 0.0,
    free_storage: 0.0,
    uploads: 0.0,
    retrieval: 0.0,
    retrievals: 0.0,
    download: 0.0,
    free_download: 0.0,
    free_download_factor: 0.0,
    thawed: 0.0,
    min_days: 0,
    usable_as_main: true,
};

/// The first 10 TB of downloads a month cost $0.09 per GB, after 100 GB for free.
const AMAZON: Tariff = Tariff { download: 0.09, free_download: 100.0, ..FREE };

pub const TARIFFS: &[Tariff] = &[
    FREE,
    Tariff {
        id: "aws-deep-archive-stockholm",
        name: "Amazon Deep Archive, Stockholm",
        storage: 0.00099,
        uploads: 0.055,
        retrieval: 0.003,
        retrievals: 0.025,
        thawed: 0.023,
        min_days: 180,
        usable_as_main: false,
        ..AMAZON
    },
    Tariff {
        id: "aws-deep-archive-frankfurt",
        name: "Amazon Deep Archive, Frankfurt",
        storage: 0.0018,
        uploads: 0.06,
        retrieval: 0.005,
        retrievals: 0.03,
        thawed: 0.0245,
        min_days: 180,
        usable_as_main: false,
        ..AMAZON
    },
    Tariff { id: "aws-standard-stockholm", name: "Amazon S3, Stockholm", storage: 0.023, uploads: 0.005, ..AMAZON },
    Tariff {
        id: "backblaze-b2",
        name: "Backblaze B2",
        storage: 0.00695,
        free_storage: 10.0,
        download: 0.01,
        free_download_factor: 3.0,
        ..FREE
    },
    Tariff {
        id: "hetzner-storage-box",
        name: "Hetzner Storage Box",
        currency: Currency::Eur,
        plans: &[(1_000.0, 3.20), (5_000.0, 10.90), (10_000.0, 20.80), (20_000.0, 40.60)],
        ..FREE
    },
    // The price new customers pay from January 2027.
    Tariff { id: "cloudflare-r2", name: "Cloudflare R2", storage: 0.0185, free_storage: 10.0, uploads: 0.0045, ..FREE },
    Tariff { id: "wasabi", name: "Wasabi", storage: 0.00799, min_storage: 1_000.0, min_days: 90, ..FREE },
];

pub fn tariff(id: &str) -> Option<&'static Tariff> {
    TARIFFS.iter().find(|t| t.id == id)
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Estimate {
    pub per_month: f64,
    /// Once, for the first upload.
    pub first_upload: f64,
    /// Once, for getting everything back.
    pub full_restore: f64,
}

impl Tariff {
    /// `None` if the place has no plan that is large enough.
    pub fn estimate(&self, bytes: u64, uploads: u64) -> Option<Estimate> {
        let gb = bytes as f64 / GB;
        let per_month = if self.plans.is_empty() {
            (gb - self.free_storage).max(self.min_storage).max(0.0) * self.storage
        } else {
            self.plans.iter().find(|(included, _)| gb <= *included)?.1
        };
        Some(Estimate {
            per_month,
            first_upload: uploads as f64 / 1_000.0 * self.uploads,
            full_restore: self.restore(bytes, uploads, bytes, bytes),
        })
    }

    /// The cost of a restore: `thaw_bytes` leave the archive in `packs` bundles, and
    /// `download_bytes` of them come home. A thawed copy is kept for a week.
    pub fn restore(&self, thaw_bytes: u64, packs: u64, download_bytes: u64, stored_bytes: u64) -> f64 {
        let (thaw, download) = (thaw_bytes as f64 / GB, download_bytes as f64 / GB);
        let free = self.free_download.max(self.free_download_factor * stored_bytes as f64 / GB);
        thaw * (self.retrieval + self.thawed * 7.0 / 30.0)
            + packs as f64 / 1_000.0 * self.retrievals
            + (download - free).max(0.0) * self.download
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TB: u64 = 1_000_000_000_000;

    #[test]
    fn two_terabytes() {
        let of = |id| tariff(id).unwrap().estimate(2 * TB, 14_902).unwrap();
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.01, "{a} is not {b}");
        near(of("aws-deep-archive-stockholm").per_month, 1.98);
        // 6.00 out of the archive, 10.73 thawed for a week, 0.37 requests, 171.00 download
        near(of("aws-deep-archive-stockholm").full_restore, 188.11);
        near(of("backblaze-b2").per_month, 13.83);
        near(of("backblaze-b2").full_restore, 0.0);
        near(of("hetzner-storage-box").per_month, 10.90);
        assert!(tariff("hetzner-storage-box").unwrap().estimate(30 * TB, 1).is_none());
        near(tariff("wasabi").unwrap().estimate(TB / 10, 1).unwrap().per_month, 7.99);
    }
}
