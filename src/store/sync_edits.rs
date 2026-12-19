use super::{AdditionSource, MAX_QUANTITY, Recorder, Store, storage};
use crate::{
    catalog::Entry,
    collection_sync::{Change, Edit, EditReply, Outcome, PositionKey, Rejection},
};
use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::HashMap;

fn invalid() -> Outcome {
    Outcome::Rejected {
        reason: Rejection::InvalidEdit,
    }
}

impl Store {
    /// Authorization and the source/revision checks share the write lock with
    /// the change. A revoke or restore cannot slip between them.
    pub(crate) fn apply_sync_edit(
        &self,
        credential: &[u8; 32],
        edit: Edit,
    ) -> Result<Option<EditReply>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let Some(source) = self.sync_device_source(credential)? else {
            return Ok(None);
        };
        let operation_id = edit.operation_id;
        let outcome = if edit.source.collection_id != source.collection_id {
            Outcome::Rejected {
                reason: Rejection::WrongCollection,
            }
        } else if edit.source.generation != source.generation {
            Outcome::Restored { source }
        } else {
            let id = operation_id.to_string();
            let saved: Option<(String, String)> = tx
                .query_row(
                    "SELECT request,outcome FROM sync_receipts WHERE operation_id=?",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((request, result)) = saved {
                if serde_json::from_str::<Edit>(&request)? == edit {
                    serde_json::from_str(&result)?
                } else {
                    Outcome::Rejected {
                        reason: Rejection::OperationIdReused,
                    }
                }
            } else {
                let result = self.apply_change(&tx, &edit.change)?;
                // A retry after a lost reply must never turn a rejection or
                // conflict into a write, even if the collection has changed.
                tx.execute(
                    "INSERT INTO sync_receipts VALUES(?,?,?)",
                    params![
                        id,
                        serde_json::to_string(&edit)?,
                        serde_json::to_string(&result)?
                    ],
                )?;
                result
            }
        };
        tx.commit()?;
        Ok(Some(EditReply {
            operation_id,
            outcome,
        }))
    }

    fn apply_change(&self, tx: &Transaction<'_>, change: &Change) -> Result<Outcome> {
        let (key, quantity) = match change {
            Change::Add { card } => {
                let Ok(row) = Self::prepare_manual_card(card) else {
                    return Ok(invalid());
                };
                let mut sets = HashMap::new();
                let entry = Self::stage_manual_row(tx, &mut sets, row, None)?;
                let key = PositionKey {
                    printing_id: entry.printing_id.clone(),
                    language: entry.language.clone(),
                    finish: card.finish,
                };
                let total = quantity(tx, &key)? + entry.quantity;
                if total > MAX_QUANTITY {
                    return Ok(invalid());
                }
                add(tx, &entry)?;
                for saved in sets.values() {
                    Self::write_set(tx, &saved.catalog, saved.complete)?;
                }
                (key, total)
            }
            Change::SetQuantity { key, revision, .. } | Change::Remove { key, revision } => {
                let desired = match change {
                    Change::SetQuantity { quantity, .. }
                        if (1..=MAX_QUANTITY).contains(quantity) =>
                    {
                        *quantity
                    }
                    Change::Remove { .. } => 0,
                    _ => return Ok(invalid()),
                };
                if revision.is_empty() || key.language.is_empty() || key.printing_id.is_empty() {
                    return Ok(invalid());
                }
                let current = self.sync_revision(key)?;
                if current.as_ref() != Some(revision) {
                    let current = if current.is_some() {
                        self.conflict_position(key)?.map(Box::new)
                    } else {
                        None
                    };
                    return Ok(Outcome::Conflict { current });
                }
                let before = quantity(tx, key)?;
                if desired == 0 {
                    tx.execute(
                        "DELETE FROM inventory WHERE printing_id=? AND language=? AND finish=?",
                        params![key.printing_id, key.language, key.finish.key()],
                    )?;
                    storage::prune_locations(tx)?;
                } else if desired < before {
                    tx.execute(
                        "UPDATE inventory SET quantity=?
                         WHERE printing_id=? AND language=? AND finish=?",
                        params![desired, key.printing_id, key.language, key.finish.key()],
                    )?;
                } else if desired > before {
                    add(
                        tx,
                        &Entry {
                            printing_id: key.printing_id.clone(),
                            language: key.language.clone(),
                            finish: key.finish.key().to_owned(),
                            quantity: desired - before,
                        },
                    )?;
                }
                (key.clone(), desired)
            }
        };
        let revision = if quantity == 0 {
            None
        } else {
            Some(
                self.sync_revision(&key)?
                    .context("missing saved revision")?,
            )
        };
        Ok(Outcome::Applied {
            key,
            quantity,
            revision,
        })
    }
}

fn quantity(tx: &Transaction<'_>, key: &PositionKey) -> Result<u32> {
    Ok(tx
        .query_row(
            "SELECT quantity FROM inventory WHERE printing_id=? AND language=? AND finish=?",
            params![key.printing_id, key.language, key.finish.key()],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

fn add(tx: &Transaction<'_>, entry: &Entry) -> Result<()> {
    let activity = Recorder::start(tx, AdditionSource::Android)?;
    Store::write_entry(&activity, entry, None)?;
    activity.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{ManualCard, ManualFinish},
        decks::{DeckEdit, DeckPosition},
    };
    use uuid::Uuid;

    #[test]
    fn lost_rejection_and_conflict_replies_survive_restart_and_inventory_changes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("db");
        let mut desktop = Store::open(&path)?;
        let hash = [19; 32];
        let source = desktop.grant_sync_device(Uuid::new_v4(), "Phone", &hash)?;
        let card = ManualCard {
            name: "Paper Star".into(),
            language: "en".into(),
            quantity: MAX_QUANTITY,
            ..ManualCard::default()
        };
        desktop.add_manual_cards(Uuid::new_v4(), std::slice::from_ref(&card))?;
        let entry = desktop.copies()?.remove(0);
        let key = PositionKey {
            printing_id: entry.printing_id.clone(),
            language: entry.language.clone(),
            finish: card.finish,
        };
        let rejected_id = Uuid::new_v4();
        let conflict_id = Uuid::new_v4();
        let add = |operation_id| Edit {
            operation_id,
            source: source.clone(),
            change: Change::Add {
                card: ManualCard {
                    quantity: 1,
                    ..card.clone()
                },
            },
        };
        let stale = || Edit {
            operation_id: conflict_id,
            source: source.clone(),
            change: Change::Remove {
                key: key.clone(),
                revision: "stale".into(),
            },
        };
        let rejected = desktop.apply_sync_edit(&hash, add(rejected_id))?.unwrap();
        assert_eq!(rejected.outcome, invalid());
        let conflict = desktop.apply_sync_edit(&hash, stale())?.unwrap();
        assert!(
            matches!(&conflict.outcome, Outcome::Conflict { current: Some(row) } if row.quantity == MAX_QUANTITY)
        );
        drop(desktop);
        let mut reopened = Store::open(&path)?;
        reopened.adjust_quantity(&entry, false)?;
        assert_eq!(
            reopened.apply_sync_edit(&hash, add(rejected_id))?,
            Some(rejected)
        );
        assert_eq!(reopened.apply_sync_edit(&hash, stale())?, Some(conflict));
        assert_eq!(
            reopened
                .apply_sync_edit(&hash, add(conflict_id))?
                .unwrap()
                .outcome,
            Outcome::Rejected {
                reason: Rejection::OperationIdReused
            }
        );
        assert_eq!(reopened.copies()?[0].quantity, MAX_QUANTITY - 1);
        assert_eq!(reopened.inventory_activity(10)?.len(), 1);
        Ok(())
    }

    #[test]
    fn merged_addition_respects_the_limit_and_decreases_are_not_additions() -> Result<()> {
        let db = Store::open(std::path::Path::new(":memory:"))?;
        let hash = [8; 32];
        let source = db.grant_sync_device(Uuid::new_v4(), "Phone", &hash)?;
        let change = |change| -> Result<Outcome> {
            Ok(db
                .apply_sync_edit(
                    &hash,
                    Edit {
                        source: source.clone(),
                        operation_id: Uuid::new_v4(),
                        change,
                    },
                )?
                .unwrap()
                .outcome)
        };
        let manual = |quantity| Change::Add {
            card: ManualCard {
                name: "Paper Sail".into(),
                language: "de".into(),
                quantity,
                ..ManualCard::default()
            },
        };
        change(manual(MAX_QUANTITY - 1))?;
        let Outcome::Applied {
            key,
            quantity,
            revision: Some(revision),
        } = change(manual(1))?
        else {
            anyhow::bail!("missing receipt")
        };
        assert_eq!(quantity, MAX_QUANTITY);
        assert_eq!(change(manual(1))?, invalid());
        assert_eq!(db.copies()?[0].quantity, MAX_QUANTITY);
        change(Change::SetQuantity {
            key,
            quantity: 2,
            revision,
        })?;
        assert_eq!(db.copies()?[0].quantity, 2);
        let history = db.inventory_activity(10)?;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].copies, 1);
        assert_eq!(history[0].source, AdditionSource::Android);
        Ok(())
    }

    #[test]
    fn rollback_and_replay_leave_recreated_foil_and_other_finishes_intact() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("db");
        let mut desktop = Store::open(&path)?;
        let phone = Store::open(&path)?;
        let hash = [5; 32];
        let source = desktop.grant_sync_device(Uuid::new_v4(), "Phone", &hash)?;
        let card = ManualCard {
            name: "Paper Sail".into(),
            set: Some("grd".into()),
            collector_number: Some("7a".into()),
            language: "de".into(),
            finish: ManualFinish::Foil,
            quantity: 1,
            ..ManualCard::default()
        };
        desktop.add_manual_cards_at(
            Uuid::new_v4(),
            std::slice::from_ref(&card),
            None,
            "Binder B",
        )?;
        let foil = desktop.copies()?[0].clone();
        desktop.add_manual_cards_at(
            Uuid::new_v4(),
            &[ManualCard {
                finish: ManualFinish::Etched,
                ..card.clone()
            }],
            None,
            "Binder C",
        )?;
        for name in ["Morning", "Night"] {
            let deck = desktop.create_deck(name)?;
            desktop.edit_deck(
                deck.id,
                &DeckEdit::Attach {
                    positions: vec![DeckPosition::from(&foil)],
                },
            )?;
        }
        let key = PositionKey {
            printing_id: foil.printing_id.clone(),
            language: foil.language.clone(),
            finish: card.finish,
        };
        let revision = desktop.sync_revision(&key)?.unwrap();
        let change = |id, change| {
            phone.apply_sync_edit(
                &hash,
                Edit {
                    operation_id: id,
                    source: source.clone(),
                    change,
                },
            )
        };
        let increase = || Change::SetQuantity {
            key: key.clone(),
            revision: revision.clone(),
            quantity: 3,
        };
        phone.0.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON sync_receipts BEGIN SELECT RAISE(ABORT,'disk error'); END;")?;
        let id = Uuid::new_v4();
        assert!(change(id, increase()).is_err());
        assert_eq!(desktop.inventory_activity(10)?.len(), 2);
        assert_eq!(desktop.sync_revision(&key)?, Some(revision.clone()));
        phone.0.execute_batch("DROP TRIGGER fail")?;
        let applied = change(id, increase())?;
        assert_eq!(applied, change(id, increase())?);
        for name in ["Morning", "Night"] {
            assert_eq!(desktop.deck_named(name)?.entries[0].quantity, 3);
        }
        let current = desktop.sync_revision(&key)?.unwrap();
        let remove = || Change::Remove {
            key: key.clone(),
            revision: current.clone(),
        };
        let id = Uuid::new_v4();
        let removed = change(id, remove())?;
        assert!(matches!(
            removed,
            Some(EditReply {
                outcome: Outcome::Applied {
                    quantity: 0,
                    revision: None,
                    ..
                },
                ..
            })
        ));
        for name in ["Morning", "Night"] {
            assert!(desktop.deck_named(name)?.entries.is_empty());
        }
        assert_eq!(
            desktop.collection_positions()?[0].location.as_deref(),
            Some("Binder C")
        );
        assert!(matches!(
            change(Uuid::new_v4(), remove())?.unwrap().outcome,
            Outcome::Conflict { current: None }
        ));
        desktop.add_manual_cards(Uuid::new_v4(), &[card])?;
        assert_eq!(removed, change(id, remove())?);
        assert!(
            matches!(change(Uuid::new_v4(),remove())?.unwrap().outcome,Outcome::Conflict{current:Some(p)} if p.quantity==1 && p.location.is_none())
        );
        assert_eq!(desktop.copies()?.len(), 2);
        Ok(())
    }
}
