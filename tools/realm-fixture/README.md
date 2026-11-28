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

`tests/data/lazer-client.realm` is different: lazer itself wrote it. It was built from source (`dotnet build osu.Desktop -c Release`)
and run with `XDG_DATA_HOME` pointing at an empty folder and some `.osz` paths as arguments. **lazer deletes archives
after importing them**, so pass copies, never files you want to keep.
