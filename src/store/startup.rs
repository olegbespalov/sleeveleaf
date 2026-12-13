use super::*;

// A derived gallery cache only. Batch entry and pairing read the canonical
// catalog, and the normal desktop update path can always replace this snapshot.
impl Store {
    pub fn desktop_startup(&self) -> Result<DesktopUpdate> {
        self.read_snapshot(|db| db.gallery_startup())
            .or_else(|_| self.desktop_update(None, None))
    }

    fn gallery_startup(&self) -> Result<DesktopUpdate> {
        let data_version = self.data_version()?;
        let inventory = self.read_desktop_inventory()?;
        let mut required = self
            .0
            .prepare("SELECT DISTINCT printing_id FROM addition_positions")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        required.extend(inventory.copies.iter().map(|e| e.printing_id.clone()));
        let mut set_numbers = self.set_numbers()?;
        let mut cached = HashSet::new();
        let mut query = self.0.prepare("SELECT code, numbers FROM gallery_cache")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let code: String = row.get(0)?;
            cached.insert(code.clone());
            set_numbers
                .entry(code)
                .or_insert(serde_json::from_str(&row.get::<_, String>(1)?)?);
        }
        let mut sets = Self::decode_sets(
            &self.0,
            "SELECT coalesce(g.body,s.body), s.complete FROM set_catalogs s
             LEFT JOIN gallery_cache g ON g.code=s.code",
        )?;
        // An offline addition can use a previously unowned printing without
        // changing its catalog. Rebuild if it isn't in the cached projection.
        let mut missing: HashSet<_> = required.iter().map(String::as_str).collect();
        for p in sets.iter().flat_map(|s| &s.catalog.printings) {
            missing.remove(p.id.as_str());
        }
        if !cached.is_empty() && !missing.is_empty() {
            let mut query = self.0.prepare(
                "SELECT code FROM gallery_cache g WHERE EXISTS (
                    SELECT 1 FROM json_each(g.omitted)
                    WHERE value IN (SELECT value FROM json_each(?))
                )",
            )?;
            let mut rebuild = HashSet::new();
            for code in query.query_map([serde_json::to_string(&missing)?], |row| {
                row.get::<_, String>(0)
            })? {
                rebuild.insert(code?);
            }
            for set in &mut sets {
                if rebuild.contains(&set.catalog.code) {
                    cached.remove(&set.catalog.code);
                    *set = self
                        .set_catalog(&set.catalog.code)?
                        .context("missing catalog")?;
                }
            }
        }
        for set in &mut sets {
            let c = &mut set.catalog;
            if !set.complete || cached.contains(&c.code) {
                continue;
            }
            let numbers: HashSet<_> = c
                .printings
                .iter()
                .filter(|p| !p.is_manual())
                .map(|p| p.number.clone())
                .collect();
            let keep: HashSet<_> = c
                .printings
                .iter()
                .filter(|p| required.contains(&p.id))
                .map(|p| p.number.clone())
                .collect();
            let omitted = serde_json::to_string(
                &c.printings
                    .iter()
                    .filter(|p| !keep.contains(&p.number))
                    .map(|p| &p.id)
                    .collect::<Vec<_>>(),
            )?;
            c.printings.retain(|p| keep.contains(&p.number));
            self.0.execute(
                "INSERT OR REPLACE INTO gallery_cache VALUES (?,?,?,?)",
                params![
                    c.code,
                    serde_json::to_string(c)?,
                    serde_json::to_string(&numbers)?,
                    omitted
                ],
            )?;
            set_numbers.entry(c.code.clone()).or_insert(numbers);
        }
        let deferred = sets
            .iter()
            .filter(|s| s.complete)
            .map(|s| s.catalog.code.clone())
            .collect();
        Ok(DesktopUpdate {
            data_version,
            inventory,
            catalogs: DesktopCatalogs::All {
                sets,
                set_numbers,
                deferred,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_gallery_keeps_translations_progress_history_and_newly_owned_numbers() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        let mut catalog = crate::catalog::fixture::catalog();
        db.cache_full_set(catalog.clone())?;
        let batch = |id: &str| Batch {
            id: Uuid::new_v4(),
            set: "demo".into(),
            entries: vec![Entry {
                printing_id: id.into(),
                language: "en".into(),
                finish: "nonfoil".into(),
                quantity: 1,
            }],
        };
        db.apply(&catalog, &batch("en-47a"))?;
        let load = || -> Result<Catalog> {
            let update = Store::open(&path)?.desktop_startup()?;
            let DesktopCatalogs::All {
                mut sets,
                set_numbers,
                ..
            } = update.catalogs
            else {
                anyhow::bail!("missing startup catalogs");
            };
            assert_eq!(set_numbers["demo"].len(), 2);
            Ok(sets.remove(0).catalog)
        };
        for _ in 0..2 {
            let gallery = load()?;
            assert!(gallery.printing("de-47a").is_some());
            assert!(gallery.printing("en-122").is_none());
        }
        assert!(
            db.set_catalog("demo")?
                .unwrap()
                .catalog
                .printing("en-122")
                .is_some()
        );
        db.apply(&catalog, &batch("en-122"))?;
        assert!(load()?.printing("en-122").is_some());
        let latest = db.inventory_activity(1)?[0].id;
        assert!(db.undo_latest_addition(latest)?);
        catalog.name = "Revised garden".into();
        db.cache_full_set(catalog)?;
        let refreshed = load()?;
        assert_eq!(refreshed.name, "Revised garden");
        assert!(refreshed.printing("en-122").is_some());
        Ok(())
    }
}
