# realm-fixture

Writes synthetic osu!lazer-style Realm databases with the official Realm .NET library (20.1.0, the version
lazer uses), for testing the read-only reader in `src/osu/realm.rs`. Needs the .NET 8+ SDK.

```sh
cd tools/realm-fixture
dotnet run -c Release -- ../../tests/data/lazer-sample.realm 120 churn   # the test fixture (+ .truth.json)
dotnet run -c Release -- /tmp/huge.realm 30000 churn                     # a large database
dotnet run -c Release -- store <extracted .osz folder> <lazer root>      # a fake lazer install
cargo run --release --example inspect -- --realm /tmp/huge.realm         # checks every lookup
```

`churn` deletes every fifth beatmap set and replaces some audio files afterwards, so the file has free
space, non-compact row keys and multi-level cluster trees like a long-used client.
