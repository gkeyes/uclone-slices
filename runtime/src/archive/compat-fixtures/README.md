# Historical archive regression inputs

These four `.ucsbackup` files contain synthetic test data only. They were written by the archive API at the published `v0.2.7` commit `887ae7d7f0721859fff889eb34a71f063733bf29` using its original lockfile (`zstd` 0.13.3 / libzstd 1.5.7). Version labels refer to archive manifest formats 1 and 2, not app versions. The encrypted fixtures use a public test-only passphrase defined by the test module.

| Fixture | SHA-256 |
| --- | --- |
| `v1-age.ucsbackup` | `5cb43a19ada0563051bce09dba235ce16652813518a6d495abde40a98b2a1172` |
| `v1-plain.ucsbackup` | `8a3aa5438dacd1a1060edeb0a2ab7dfe07aeb5f47c00e88c5478c1a85b22152b` |
| `v2-age.ucsbackup` | `029c902a919672ff1afbdf2dc2ed77f3343f141579f169fbd19034eac51bdee0` |
| `v2-plain.ucsbackup` | `ba3898edcb8dd8e8907cb766557a563656935322718be1bb189f1ab82ae184ce` |

The current test previews and fully restores each archive into temporary directories, checking the manifest, CE/DE contents, profile exclusions, file modes, and timestamps. It does not replace the Android restore and SAF acceptance test. Do not regenerate with the candidate version: use the historical checkout and the generator documented in `archive_compat.rs`; encryption is randomized so new fixture hashes will differ.
