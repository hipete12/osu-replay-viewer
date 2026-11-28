using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Realms;

[MapTo("File")]
public class RealmFile : RealmObject
{
    [PrimaryKey] public string Hash { get; set; } = string.Empty;
    [Backlink(nameof(RealmNamedFileUsage.File))] public IQueryable<RealmNamedFileUsage> Usages { get; } = null!;
}

public class RealmNamedFileUsage : EmbeddedObject
{
    public RealmFile File { get; set; } = null!;
    public string Filename { get; set; } = null!;
}

[MapTo("BeatmapMetadata")]
public class BeatmapMetadata : RealmObject
{
    public string Title { get; set; } = string.Empty;
    public string TitleUnicode { get; set; } = string.Empty;
    public string Artist { get; set; } = string.Empty;
    public string Source { get; set; } = string.Empty;
    public string Tags { get; set; } = string.Empty;
    public IList<string> UserTags { get; } = null!;
    public int PreviewTime { get; set; } = -1;
    public string AudioFile { get; set; } = string.Empty;
    public string BackgroundFile { get; set; } = string.Empty;
}

[MapTo("BeatmapSet")]
public class BeatmapSetInfo : RealmObject
{
    [PrimaryKey] public Guid ID { get; set; }
    [Indexed] public int OnlineID { get; set; } = -1;
    public DateTimeOffset DateAdded { get; set; }
    public DateTimeOffset? DateRanked { get; set; }
    public IList<BeatmapInfo> Beatmaps { get; } = null!;
    public IList<RealmNamedFileUsage> Files { get; } = null!;
    [MapTo("Status")] public int StatusInt { get; set; }
    public bool DeletePending { get; set; }
    public string Hash { get; set; } = string.Empty;
    public bool Protected { get; set; }
}

[MapTo("Beatmap")]
public class BeatmapInfo : RealmObject
{
    [PrimaryKey] public Guid ID { get; set; }
    public string DifficultyName { get; set; } = string.Empty;
    public BeatmapMetadata Metadata { get; set; } = null!;
    public BeatmapSetInfo? BeatmapSet { get; set; }
    [Indexed] public int OnlineID { get; set; } = -1;
    public double Length { get; set; }
    public string Hash { get; set; } = string.Empty;
    public double StarRating { get; set; } = -1;
    [Indexed] public string MD5Hash { get; set; } = string.Empty;
    public bool Hidden { get; set; }
    public double? EditorTimestamp { get; set; }
}

static class P
{
    static readonly Random R = new(42);
    static string Hex(int bytes) { var b = new byte[bytes]; R.NextBytes(b); return Convert.ToHexString(b).ToLowerInvariant(); }
    static string Words(int n) => string.Join(' ', Enumerable.Range(0, n).Select(_ => Hex(R.Next(1, 6))));

    // `store <extracted set folder> <lazer root>`: copies the files into a lazer-style store and records them.
    static void Store(string src, string root)
    {
        root = Path.GetFullPath(root);
        Directory.CreateDirectory(root);
        var realmPath = Path.Combine(root, "client.realm");
        if (File.Exists(realmPath)) File.Delete(realmPath);
        using var realm = Realm.GetInstance(new RealmConfiguration(realmPath) { SchemaVersion = 52 });
        realm.Write(() =>
        {
            var set = realm.Add(new BeatmapSetInfo { ID = Guid.NewGuid(), DateAdded = DateTimeOffset.Now, Hash = Hex(32) });
            foreach (var file in Directory.EnumerateFiles(src, "*", SearchOption.AllDirectories))
            {
                var bytes = File.ReadAllBytes(file);
                string hash = Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant();
                var dest = Path.Combine(root, "files", hash[..1], hash[..2], hash);
                Directory.CreateDirectory(Path.GetDirectoryName(dest)!);
                File.WriteAllBytes(dest, bytes);
                var rf = realm.Find<RealmFile>(hash) ?? realm.Add(new RealmFile { Hash = hash });
                string name = Path.GetRelativePath(src, file).Replace('\\', '/');
                set.Files.Add(new RealmNamedFileUsage { File = rf, Filename = name });
                if (name.EndsWith(".osu"))
                    set.Beatmaps.Add(new BeatmapInfo { ID = Guid.NewGuid(), Metadata = new BeatmapMetadata(), BeatmapSet = set, Hash = hash, MD5Hash = Convert.ToHexString(MD5.HashData(bytes)).ToLowerInvariant() });
            }
            Console.WriteLine($"{set.Files.Count} files, {set.Beatmaps.Count} beatmaps");
        });
    }

    static void Main(string[] args)
    {
        if (args[0] == "store") { Store(args[1], args[2]); return; }
        var path = Path.GetFullPath(args[0]);
        int sets = int.Parse(args[1]);
        bool churn = args.Length > 2 && args[2] == "churn";
        foreach (var f in new[] { path, path + ".lock", path + ".note" }) if (File.Exists(f)) File.Delete(f);
        var cfg = new RealmConfiguration(path) { SchemaVersion = 52 };
        using var realm = Realm.GetInstance(cfg);
        var truth = new Dictionary<string, object>();
        var allSets = new List<BeatmapSetInfo>();
        for (int batch = 0; batch < sets; batch += 200)
        {
            realm.Write(() =>
            {
                for (int s = batch; s < Math.Min(sets, batch + 200); s++)
                {
                    var set = new BeatmapSetInfo { ID = Guid.NewGuid(), OnlineID = s, DateAdded = DateTimeOffset.UnixEpoch.AddDays(s), Hash = Hex(32), StatusInt = s % 5 };
                    if (s % 3 == 0) set.DateRanked = DateTimeOffset.UnixEpoch.AddDays(s + 7);
                    realm.Add(set);
                    // Shared files (same hash used by many sets) exercise the File table's primary key reuse.
                    string audioName = s % 4 == 0 ? "audio.mp3" : s % 4 == 1 ? $"{Words(3)} - full version (cut).ogg" : "song.mp3";
                    string bgName = s % 7 == 0 ? $"backgrounds/{Words(8)} extremely long background name to force long strings {Words(10)}.jpg" : "bg.jpg";
                    var names = new List<string> { audioName, bgName, "normal-hitclap.wav", "soft-hitwhistle2.wav" };
                    var files = new Dictionary<string, string>();
                    foreach (var n in names)
                    {
                        string h = n.EndsWith(".wav") && s % 2 == 0 ? Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(n))).ToLowerInvariant() : Hex(32);
                        var file = realm.Find<RealmFile>(h) ?? realm.Add(new RealmFile { Hash = h });
                        set.Files.Add(new RealmNamedFileUsage { File = file, Filename = n });
                        files[n] = h;
                    }
                    int diffs = 1 + s % 6;
                    for (int d = 0; d < diffs; d++)
                    {
                        string osuName = $"Artist {s} - Title (Mapper) [Diff {d}].osu";
                        string osuHash = Hex(32), md5 = Hex(16);
                        var file = realm.Add(new RealmFile { Hash = osuHash });
                        set.Files.Add(new RealmNamedFileUsage { File = file, Filename = osuName });
                        var meta = new BeatmapMetadata { Title = $"Title {s}", TitleUnicode = $"タイトル {s}", Artist = $"Artist {s}", Tags = Words(R.Next(0, 40)), AudioFile = audioName, BackgroundFile = bgName, PreviewTime = s * 10 };
                        if (d == 0) { meta.UserTags.Add("tech"); meta.UserTags.Add("streams"); }
                        var b = new BeatmapInfo { ID = Guid.NewGuid(), DifficultyName = $"Diff {d}", Metadata = meta, BeatmapSet = set, OnlineID = s * 10 + d, Length = 1000.5 * d, Hash = osuHash, StarRating = d * 1.1, MD5Hash = md5, Hidden = d == 5 };
                        if (d == 2) b.EditorTimestamp = 1234.5;
                        set.Beatmaps.Add(b);
                        truth[md5] = new { audio = files[audioName], audioName, bg = files[bgName], bgName, osu = osuHash, set = s };
                    }
                    allSets.Add(set);
                }
            });
        }
        if (churn)
        {
            // Deletions and edits leave free space and move nodes around, like a long-used client.
            realm.Write(() =>
            {
                for (int s = 0; s < sets; s += 5)
                {
                    var set = allSets[s];
                    foreach (var b in set.Beatmaps.ToList()) { truth.Remove(b.MD5Hash); realm.Remove(b.Metadata); realm.Remove(b); }
                    realm.Remove(set);
                }
            });
            realm.Write(() =>
            {
                for (int s = 1; s < sets; s += 5)
                {
                    var set = allSets[s];
                    // Replace the audio file (as an update of the beatmap set would).
                    var usage = set.Files.First(f => f.Filename == set.Beatmaps[0].Metadata.AudioFile);
                    string h = Hex(32);
                    usage.File = realm.Add(new RealmFile { Hash = h });
                    foreach (var b in set.Beatmaps) { var t = JsonSerializer.SerializeToElement(truth[b.MD5Hash]); truth[b.MD5Hash] = new { audio = h, audioName = t.GetProperty("audioName").GetString(), bg = t.GetProperty("bg").GetString(), bgName = t.GetProperty("bgName").GetString(), osu = t.GetProperty("osu").GetString(), set = s }; }
                }
            });
        }
        File.WriteAllText(path + ".truth.json", JsonSerializer.Serialize(truth));
        Console.WriteLine($"{sets} sets, {truth.Count} beatmaps, {realm.All<RealmFile>().Count()} files");
    }
}
