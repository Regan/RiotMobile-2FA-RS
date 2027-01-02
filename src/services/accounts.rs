use std::ops::Deref;

use anyhow::Result;
use uuid::Uuid;

use crate::core::legacy_import::{ImportApplySummary, ImportPlanRow, apply_import_plan};
use crate::core::models::Account;
use crate::core::storage::AccountVault;

/// The repository publishes its new slice only after the durable write succeeds.
pub trait AccountRepository: Deref<Target = [Account]> {
    fn replace(&mut self, accounts: Vec<Account>) -> Result<()>;
}

impl AccountRepository for AccountVault {
    fn replace(&mut self, accounts: Vec<Account>) -> Result<()> {
        AccountVault::replace(self, accounts)
    }
}

/// Local to one open vault. Never serialized, derived from a secret, or supplied by an import.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AccountId(Uuid);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccountKey {
    pub(crate) id: AccountId,
    revision: u64,
}

impl AccountKey {
    fn new() -> Self {
        Self {
            id: AccountId(Uuid::new_v4()),
            revision: 0,
        }
    }
}

pub(crate) struct Snapshot {
    pub key: AccountKey,
    pub account: Account,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum EditError {
    #[error("The account list changed. Review your selection and try again.")]
    Stale,
    #[error("This account is already saved. Use Refresh Session on the existing card.")]
    Duplicate,
    #[error("Could not save the account vault")]
    Save(#[from] anyhow::Error),
}

/// Parallel keys live here so the wire format and value equality of Account stay unchanged.
/// Reordering moves keys with their rows. Imports append or edit in place.
pub struct Accounts<R = AccountVault> {
    repo: R,
    keys: Vec<AccountKey>,
    generation: u64,
}

impl<R: AccountRepository> Deref for Accounts<R> {
    type Target = [Account];
    fn deref(&self) -> &[Account] {
        &self.repo
    }
}

impl<R: AccountRepository> Accounts<R> {
    pub fn new(repo: R) -> Self {
        let keys = repo.iter().map(|_| AccountKey::new()).collect();
        Self {
            repo,
            keys,
            generation: 0,
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn key(&self, index: usize) -> AccountKey {
        self.keys[index]
    }

    pub(crate) fn index_of(&self, key: AccountKey) -> Result<usize, EditError> {
        self.keys
            .iter()
            .position(|k| *k == key)
            .ok_or(EditError::Stale)
    }

    pub(crate) fn current(&self, key: AccountKey) -> bool {
        self.keys.contains(&key)
    }

    pub(crate) fn lookup(&self, key: AccountKey) -> Option<&Account> {
        self.index_of(key).ok().map(|index| &self[index])
    }

    pub(crate) fn contains_id(&self, id: AccountId) -> bool {
        self.keys.iter().any(|key| key.id == id)
    }

    pub(crate) fn snapshot(&self, key: AccountKey) -> Result<Snapshot, EditError> {
        Ok(Snapshot {
            key,
            account: self[self.index_of(key)?].clone(),
        })
    }

    pub(crate) fn move_to(
        &mut self,
        source: AccountKey,
        target: AccountKey,
    ) -> Result<(), EditError> {
        let from = self.index_of(source)?;
        let to = self.index_of(target)?;
        if from == to {
            return Ok(());
        }
        let mut next = self.to_vec();
        let moved = next.remove(from);
        next.insert(to, moved);
        self.repo.replace(next)?;
        let key = self.keys.remove(from);
        self.keys.insert(to, key);
        self.generation += 1;
        Ok(())
    }

    pub(crate) fn add(&mut self, account: Account) -> Result<(), EditError> {
        let seed = account.normalized_seed();
        if self.iter().any(|a| {
            a.normalized_seed() == seed
                || account
                    .riot_id_key()
                    .is_some_and(|id| a.riot_id_key() == Some(id))
        }) {
            return Err(EditError::Duplicate);
        }
        let mut next = self.to_vec();
        next.push(account);
        self.save(next)
    }

    pub(crate) fn remove(&mut self, key: AccountKey) -> Result<Account, EditError> {
        let idx = self.index_of(key)?;
        let mut next = self.to_vec();
        let removed = next.remove(idx);
        self.repo.replace(next)?;
        self.keys.remove(idx);
        self.generation += 1;
        Ok(removed)
    }

    pub(crate) fn import(
        &mut self,
        generation: u64,
        plan: &[ImportPlanRow],
    ) -> Result<ImportApplySummary, EditError> {
        if generation != self.generation {
            return Err(EditError::Stale);
        }
        let (next, summary) = apply_import_plan(self, plan);
        self.save(next)?;
        Ok(summary)
    }

    pub(crate) fn update(&mut self, edit: Snapshot) -> Result<AccountKey, EditError> {
        let index = self.index_of(edit.key)?;
        self.update_many([edit])?;
        Ok(self.key(index))
    }

    pub(crate) fn update_many(
        &mut self,
        edits: impl IntoIterator<Item = Snapshot>,
    ) -> Result<(), EditError> {
        let mut next = self.to_vec();
        for edit in edits {
            let index = self.index_of(edit.key)?;
            next[index] = edit.account;
        }
        self.save(next)
    }

    fn save(&mut self, next: Vec<Account>) -> Result<(), EditError> {
        if next == **self {
            return Ok(());
        }
        let mut keys = self.keys.clone();
        for (key, (before, after)) in keys.iter_mut().zip(self.iter().zip(&next)) {
            if before.seed != after.seed {
                *key = AccountKey::new();
            } else if before != after {
                key.revision += 1;
            }
        }
        keys.resize_with(next.len(), AccountKey::new);
        self.repo.replace(next)?;
        self.keys = keys;
        self.generation += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::legacy_import::plan_import;

    struct MemoryRepo(Vec<Account>, bool);
    impl Deref for MemoryRepo {
        type Target = [Account];
        fn deref(&self) -> &[Account] {
            &self.0
        }
    }
    impl AccountRepository for MemoryRepo {
        fn replace(&mut self, next: Vec<Account>) -> Result<()> {
            anyhow::ensure!(!self.1, "write failed");
            self.0 = next;
            Ok(())
        }
    }

    fn fixture() -> Accounts<MemoryRepo> {
        Accounts::new(MemoryRepo(
            vec![Account::new("one", "A"), Account::new("two", "B")],
            false,
        ))
    }

    #[test]
    fn reordering_preserves_pending_session_edits() {
        let mut book = fixture();
        let first = book.key(0);
        let second = book.key(1);
        let mut pending = book.snapshot(first).unwrap();
        let generation = book.generation();
        book.move_to(first, second).unwrap();
        assert_eq!(book.key(0), second);
        assert_eq!(book.key(1), first);
        assert!(matches!(
            book.import(generation, &[]),
            Err(EditError::Stale)
        ));
        pending.account.access_token = Some("rotated".into());
        book.update(pending).unwrap();
        assert_eq!(book[1].name, "one");
        assert!(book[0].access_token.is_none());
        assert_eq!(book[1].access_token.as_deref(), Some("rotated"));
    }

    #[test]
    fn failed_reorder_preserves_the_entire_vault() {
        let mut book = fixture();
        let before = book.to_vec();
        let keys = book.keys.clone();
        book.repo.1 = true;
        assert!(book.move_to(keys[0], keys[1]).is_err());
        assert_eq!(book.keys, keys);
        assert_eq!(book.generation(), 0);
        assert_eq!(&*book, before);
    }

    #[test]
    fn enrollment_rechecks_seed_and_puuid_but_allows_reused_names() {
        let mut book = fixture();
        let mut a = Account::new("one", "C");
        a.puuid = Some("id".into());
        book.add(a.clone()).unwrap();
        a.seed = "D".into();
        assert!(matches!(book.add(a), Err(EditError::Duplicate)));
        assert!(matches!(
            book.add(Account::new("alt", " a-=")),
            Err(EditError::Duplicate)
        ));
        assert_eq!(book.len(), 3);
    }

    #[test]
    fn removing_an_earlier_row_does_not_redirect_a_pending_edit() {
        let mut book = fixture();
        let mut edit = book.snapshot(book.key(1)).unwrap();
        let removed = book.snapshot(book.key(0)).unwrap();
        book.remove(removed.key).unwrap();
        book.add(removed.account.clone()).unwrap();
        assert!(matches!(book.update(removed), Err(EditError::Stale)));
        edit.account.access_token = Some("updated".into());
        book.update(edit).unwrap();
        assert_eq!(book[0].name, "two");
        assert!(book[0].access_token.is_some());
        assert!(book[1].access_token.is_none());
    }

    #[test]
    fn old_results_and_previews_cannot_overwrite_a_newer_session() {
        let mut book = fixture();
        let generation = book.generation();
        let plan = plan_import(&book, &[Account::new("three", "C")]);
        let old = book.snapshot(book.key(0)).unwrap();
        let mut fresh = book.snapshot(old.key).unwrap();
        fresh.account.access_token = Some("fresh".into());
        let current = book.update(fresh).unwrap();
        assert!(book.current(current));
        assert!(matches!(book.update(old), Err(EditError::Stale)));
        assert!(matches!(
            book.import(generation, &plan),
            Err(EditError::Stale)
        ));
        assert_eq!(book[0].access_token.as_deref(), Some("fresh"));
    }

    #[test]
    fn failed_write_keeps_keys_and_contents_in_sync() {
        let mut book = fixture();
        book.repo.1 = true;
        let key = book.key(0);
        assert!(matches!(book.remove(key), Err(EditError::Save(_))));
        let mut edit = book.snapshot(key).unwrap();
        edit.account.name = "changed".into();
        assert!(book.update(edit).is_err());
        assert_eq!(book.generation(), 0);
        assert_eq!(book.snapshot(key).unwrap().account.name, "one");
    }

    #[test]
    fn replacing_a_seed_invalidates_pending_actions_and_card_identity() {
        use crate::core::legacy_import::ImportAction;
        let mut book = fixture();
        let mut first = book.snapshot(book.key(0)).unwrap();
        first.account.puuid = Some("same".into());
        let key = book.update(first).unwrap();
        let untouched = book.key(1);
        let mut replacement = Account::new("replacement", "CA");
        replacement.puuid = Some("same".into());
        let mut plan = plan_import(&book, &[replacement]);
        plan[0].action = ImportAction::Replace;
        book.import(book.generation(), &plan).unwrap();
        assert!(!book.contains_id(key.id));
        assert!(matches!(book.remove(key), Err(EditError::Stale)));
        assert_eq!(book[0].seed, "CA");
        assert!(book.current(untouched));
    }
}
