use super::*;

impl Mounts {
    pub(super) fn select(
        &mut self,
        mut scope: Scope,
        source: Option<Source>,
        additional: Vec<String>,
    ) -> Result<(), Failure> {
        scope.generation = scope.generation.checked_add(1).ok_or(Failure::Capacity)?;
        let mut binding = Binding::empty(scope);
        if let Some(source) = source {
            let origin = &source.origin;
            if [&origin.runtime, &origin.namespace, &origin.session]
                .into_iter()
                .any(|value| {
                    value.is_empty() || value.len() > 256 || value.chars().any(char::is_control)
                })
            {
                return Err(Failure::Payload);
            }
            binding.additional = self.domains(&source.provider, &additional)?;
            binding.source = Some(source);
        }
        let now = Instant::now();
        let due = binding
            .domains()
            .map(|(name, _)| (name.to_owned(), now))
            .collect();
        self.entries.insert(
            binding.scope.pane,
            Entry {
                binding,
                due,
                follow: None,
            },
        );
        Ok(())
    }
    pub(super) fn domains(
        &self,
        primary: &str,
        additional: &[String],
    ) -> Result<BTreeMap<String, protocol::wire::mount::Summary>, Failure> {
        if !self.providers.contains_key(primary) {
            return Err(Failure::Unavailable);
        }
        let mut states = BTreeMap::new();
        for name in additional {
            if !self.providers.contains_key(name) {
                return Err(Failure::Unavailable);
            }
            if name == primary || states.insert(name.clone(), Default::default()).is_some() {
                return Err(Failure::Payload);
            }
        }
        Ok(states)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::wire::mount::Origin;

    #[test]
    fn atomic() {
        let mut mounts = Mounts::default();
        for name in ["one", "two"] {
            mounts.providers.insert(
                name.to_string(),
                Provider {
                    executable: "/bin/true".into(),
                    arguments: vec![],
                },
            );
        }
        let scope = Scope {
            instance: [0; 16],
            pane: Id::new(3).unwrap(),
            generation: 0,
        };
        let source = Source {
            provider: "one".into(),
            origin: Origin {
                runtime: "runtime".into(),
                namespace: "space".into(),
                session: "session".into(),
            },
        };
        mounts
            .select(scope.clone(), Some(source.clone()), vec!["two".into()])
            .unwrap();
        let binding = mounts.entries[&scope.pane].binding.clone();
        assert_eq!(
            binding.domains().map(|(name, _)| name).collect::<Vec<_>>(),
            ["one", "two"]
        );
        for names in [
            vec!["two", "one"],
            vec!["two", "two"],
            vec!["two", "missing"],
        ] {
            let result = mounts.select(
                binding.scope.clone(),
                Some(source.clone()),
                names.into_iter().map(str::to_owned).collect(),
            );
            assert!(result.is_err());
            assert_eq!(mounts.entries[&scope.pane].binding, binding);
        }
    }
}
