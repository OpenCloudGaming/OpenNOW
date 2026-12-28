        // Added by build_rust.sh.
        match std::env::var("PARITY_STORE").as_deref() {
            #[cfg(target_os = "linux")]
            Ok("local") => return Self::local_only(data_dir, Box::new(UnlockedOsSecretStore)),
            Ok("encrypted") => {
                let keys = Box::new(OsSecretStore { service: KEY_SERVICE_NAME });
                let old = Box::new(OsSecretStore { service: SERVICE_NAME });
                let store = encrypted_secret_store::EncryptedSecretStore::new(data_dir.join("secure-sessions"), keys, old);
                return Self::with_store(data_dir, Box::new(store));
            }
            _ => {}
        }
