# Looks through what is about to be passed on for what belongs to the computer it was made on: folders, names, mail
# addresses, links to sessions, private notes and keys. It reads programs, texts and ZIP archives, as UTF-8 and as
# UTF-16. What is compressed inside a program stays unseen.
#
#   .\scan.ps1 -Path FOLDER_OR_FILE, ...
#
# It gives one line for each kind of finding in a file, with the first place and part of what is there, and -All gives
# every place. It ends with exit code 1 if anything has to go. What to look for comes from this computer each time:
# nothing of it is written here, and nothing is shown in full.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string[]]$Path,
    # More folders that nobody has to know of. Those of the user, Cargo, Rust and this repository are looked for anyway.
    [string[]]$Folder = @(),
    # Texts that name their authors. The addresses in them are listed, and may be in the programs too.
    [string[]]$Attribution = @('LICEN[CS]E*', 'COPYING*', 'COPYRIGHT*', 'NOTICE*', 'AUTHORS*', 'THIRD-PARTY-NOTICES*', 'Rust-*'),
    # Addresses that programs have from somewhere else, and files with such addresses.
    [string[]]$Known = @(),
    [string[]]$KnownIn = @(),
    [switch]$All
)

$ErrorActionPreference = 'Stop'

# In C#, since there are some hundred million characters to look at.
if (-not ('PrivacyScan.Scanner' -as [type])) {
    Add-Type -ReferencedAssemblies System.Core -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Text;
using System.Text.RegularExpressions;

namespace PrivacyScan {
    public class Hit {
        public string Kind; public string File; public long Offset; public string Excerpt; public bool Fails;
    }

    class Rule {
        public string Kind; public string[] Needs; public Regex Narrow; public Regex Wide; public bool IsName; public bool IsSecret;
    }

    public class Scanner {
        readonly List<Rule> rules = new List<Rule>();
        readonly List<string> own = new List<string>();
        readonly List<string> hidden = new List<string>();
        readonly HashSet<string> known = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        static readonly Encoding Latin = Encoding.GetEncoding(28591);

        // In a text of single bytes, UTF-8 looks like this.
        static string AsBytes(string text) { return Latin.GetString(Encoding.UTF8.GetBytes(text)); }

        // Where none of the words in `needs` is, the pattern is not tried. That is many times faster.
        public void Add(string kind, string[] needs, string pattern, bool isName) { Add(kind, needs, pattern, isName, false); }
        public void AddSecret(string kind, string[] needs, string pattern) { Add(kind, needs, pattern, false, true); }
        void Add(string kind, string[] needs, string pattern, bool isName, bool isSecret) {
            var options = RegexOptions.CultureInvariant | RegexOptions.Compiled | (isSecret ? 0 : RegexOptions.IgnoreCase);
            rules.Add(new Rule {
                Kind = kind, Needs = needs, IsName = isName, IsSecret = isSecret,
                Narrow = new Regex(AsBytes(pattern), options), Wide = new Regex(pattern, options)
            });
        }
        static bool HasOne(string text, string[] words, bool isNarrow) {
            foreach (var word in words) if (text.IndexOf(isNarrow ? AsBytes(word) : word, StringComparison.OrdinalIgnoreCase) >= 0) return true;
            return false;
        }

        // Never shown, wherever it is.
        public void Hide(string text) { hidden.Add(text); }
        public void AddKnownAddress(string address) { known.Add(address); }
        public void AddOwnAddress(string address) { own.Add(address); hidden.Add(address); }

        public List<Hit> Scan(string file, byte[] data, bool isAttribution) {
            var hits = new List<Hit>();
            bool isProgram = data.Length > 1 && data[0] == 'M' && data[1] == 'Z';
            Look(hits, file, Latin.GetString(data), 0, 1, isProgram, isAttribution);
            // A text in UTF-16 can begin at an odd place too.
            for (int start = 0; start < 2 && data.Length > start + 1; start++) {
                var wide = new char[(data.Length - start) / 2];
                Buffer.BlockCopy(data, start, wide, 0, wide.Length * 2);
                Look(hits, file, new string(wide), start, 2, isProgram, isAttribution);
            }
            return hits;
        }

        void Look(List<Hit> hits, string file, string text, int start, int width, bool isProgram, bool isAttribution) {
            // What one rule has found is not found again by a more general one.
            var taken = new HashSet<int>();
            foreach (var rule in rules) {
                if (!HasOne(text, rule.Needs, width == 1)) continue;
                foreach (Match match in (width == 1 ? rule.Narrow : rule.Wide).Matches(text)) {
                    if (match.Length == 0 || taken.Contains(match.Index) || taken.Contains(match.Index + match.Length - 1)) continue;
                    for (int at = match.Index; at < match.Index + match.Length; at++) taken.Add(at);
                    bool isCredit = rule.IsName && IsCredit(text, match.Index);
                    hits.Add(new Hit {
                        Kind = isCredit ? "name in a copyright line" : rule.Kind, File = file, Fails = !isCredit,
                        Offset = start + (long)match.Index * width, Excerpt = "***" + (rule.IsSecret ? "" : After(text, match.Index + match.Length))
                    });
                }
            }
            foreach (var address in own) {
                var sought = width == 1 ? AsBytes(address) : address;
                for (int at = 0; (at = text.IndexOf(sought, at, StringComparison.OrdinalIgnoreCase)) >= 0; at += sought.Length)
                    hits.Add(new Hit { Kind = "own mail address", File = file, Fails = true, Offset = start + (long)at * width, Excerpt = "***@***" });
            }
            for (int at = text.IndexOf('@'); at >= 0; at = text.IndexOf('@', at + 1)) {
                int first = at, last = at + 1;
                while (first > 0 && at - first < 80 && IsLocal(text[first - 1])) first--;
                while (last < text.Length && last - at < 120 && IsDomain(text[last])) last++;
                var name = text.Substring(first, at - first).TrimStart('.', '-', '+', '%');
                var match = Domain.Match(text.Substring(at + 1, last - at - 1));
                if (name.Length == 0 || !match.Success || name.EndsWith("git", StringComparison.OrdinalIgnoreCase)) continue;
                var whole = name + "@" + match.Value;
                if (IsOwn(whole)) continue;
                bool isKnown = isAttribution;
                if (isAttribution) known.Add(whole);
                else if (isProgram) {
                    // Tables have an address right between other words, so a known one is looked for inside.
                    isKnown = IsKnown(name + "@" + text.Substring(at + 1, last - at - 1));
                    // Among so many bytes some look like an address by chance.
                    if (!isKnown && IsChance(name, match)) continue;
                }
                hits.Add(new Hit {
                    Kind = isKnown ? "mail address of an author" : "mail address", File = file, Fails = !isKnown,
                    Offset = start + (long)(at - name.Length) * width, Excerpt = name.Substring(0, 1) + "***@" + match.Value
                });
            }
        }

        // After a domain can come the next word of a table, and names of pictures have an @ too.
        static readonly Regex Domain = new Regex(@"^(?:[A-Za-z0-9](?:[A-Za-z0-9\-]*[A-Za-z0-9])?\.)+(?!(?:png|jpe?g|svg|ico|webp|http)\b)[A-Za-z]{2,}", RegexOptions.CultureInvariant);
        static bool IsLocal(char c) { return IsDomain(c) || c == '_' || c == '%' || c == '+'; }
        static bool IsDomain(char c) { return c < 128 && (char.IsLetterOrDigit(c) || c == '.' || c == '-'); }
        bool IsOwn(string address) {
            foreach (var one in own) if (address.IndexOf(one, StringComparison.OrdinalIgnoreCase) >= 0) return true;
            return false;
        }
        bool IsKnown(string address) {
            foreach (var one in known) if (address.IndexOf(one, StringComparison.OrdinalIgnoreCase) >= 0) return true;
            return false;
        }
        static bool IsChance(string name, Match domain) {
            var labels = domain.Value.Split('.');
            var end = labels[labels.Length - 1];
            return name.Length < 2 || labels[labels.Length - 2].Length < 2 || name.Length + domain.Length < 8
                || (end != end.ToLowerInvariant() && end != end.ToUpperInvariant());
        }
        // The holder of a copyright is meant to be read.
        static bool IsCredit(string text, int at) {
            int first = Math.Max(0, at - 80);
            var before = text.Substring(first, at - first);
            before = before.Substring(before.LastIndexOfAny(new[] { '\n', '\r', '\0' }) + 1);
            return before.IndexOf("copyright", StringComparison.OrdinalIgnoreCase) >= 0;
        }
        string After(string text, int at) {
            var shown = new StringBuilder();
            for (; at < text.Length && shown.Length < 60 && text[at] >= ' ' && text[at] < 127; at++) shown.Append(text[at]);
            var rest = shown.ToString();
            foreach (var one in hidden) rest = Regex.Replace(rest, Regex.Escape(one), "***", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);
            return rest;
        }
    }
}
'@
}

$scanner = New-Object PrivacyScan.Scanner
$Known | ForEach-Object { $scanner.AddKnownAddress($_) }
foreach ($file in $KnownIn | ForEach-Object { Get-ChildItem -LiteralPath $_ -Recurse -File }) {
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($file.FullName))
    [regex]::Matches($text, '[A-Za-z0-9._%+\-]+@(?:[A-Za-z0-9\-]+\.)+[A-Za-z]{2,}') | ForEach-Object { $scanner.AddKnownAddress($_.Value) }
}

function Get-Setting([string]$Name) {
    # The repository may have an address for the public. It is the other one that has to stay here.
    $ErrorActionPreference = 'SilentlyContinue'
    if (Get-Command -Name git -CommandType Application) { git config --global --get $Name }
}

# With either slash, or two of them, and as Git Bash writes a drive.
function Get-Pattern([string]$Place) {
    $parts = $Place.TrimEnd('\', '/') -split '[\\/]+' | ForEach-Object { [regex]::Escape($_) }
    (@($parts[0] -replace ':$', ':?') + @($parts | Select-Object -Skip 1)) -join '[\\/]{1,4}'
}

$user = @((Split-Path -Leaf $env:USERPROFILE), $env:USERNAME) | Where-Object { $_ } | Sort-Object -Unique
$user | ForEach-Object { $scanner.Hide($_) }

# The most exact first.
$folders = @($Folder) + @(
    (Join-Path $PSScriptRoot '..\..'), $env:CARGO_HOME, $env:RUSTUP_HOME, $env:CARGO_TARGET_DIR, $env:TEMP,
    (Join-Path $env:USERPROFILE '.cargo'), (Join-Path $env:USERPROFILE '.rustup'), $env:USERPROFILE
)
$folders = $folders | Where-Object { $_ } | ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\') } |
    Where-Object { ($_ -split '\\').Count -gt 1 } | Sort-Object -Unique | Sort-Object Length -Descending
foreach ($place in $folders) {
    $scanner.Add('folder of this computer', (Split-Path -Leaf $place), "$(Get-Pattern $place)(?![\w-])", $false)
}
$scanner.Add('folder of a user', 'users', '(?:[a-z]:|(?<![\w.])[\\/][a-z])[\\/]{1,4}Users[\\/]{1,4}(?=[^\\/\s"''<>|:*?%$\x00-\x1f])', $false)
foreach ($name in $user) {
    # An account of that name on a website is somebody else.
    $scanner.Add('name of the user in a path', $name, "(?<![a-z0-9]\.[a-z]{2,6})[\\/]{1,4}$([regex]::Escape($name))(?=[\\/])", $false)
}
$name = Get-Setting 'user.name'
if ($name -and $name.Length -ge 4) {
    $scanner.Hide($name)
    $scanner.Add('name in the settings of Git', $name, "(?<![A-Za-z])$([regex]::Escape($name))(?![A-Za-z])", $true)
}
if ($env:COMPUTERNAME -and $env:COMPUTERNAME.Length -ge 4) {
    $scanner.Hide($env:COMPUTERNAME)
    $scanner.Add('name of this computer', $env:COMPUTERNAME, "(?<![A-Za-z0-9])$([regex]::Escape($env:COMPUTERNAME))(?![A-Za-z0-9])", $true)
}
$address = Get-Setting 'user.email'
if ($address) { $scanner.AddOwnAddress($address) }
$scanner.Add('link to a session', @('claude.ai', 'session_'), 'claude\.ai(?![\w-])|session_[0-9a-z]{16,}', $false)
$scanner.Add('private notes', @('-dev', 'claude', 'agents'),
    '\.(?:xvc|exposition|core)-dev(?![\w-])|(?:CLAUDE|AGENTS)(?:\.local)?\.md(?![\w-])', $false)
$scanner.AddSecret('private key', 'PRIVATE KEY',
    '-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----(?:\\[rn]|\s)*[A-Za-z0-9+/=:, \-]{16}')
$scanner.AddSecret('access token', @('gh', 'github_pat_', 'glpat-', 'sk-', 'AKIA', 'AIza', 'xox', 'npm_', 'eyJ'),
    ('gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{40}|glpat-[\w-]{20}|sk-(?:ant|proj)-[\w-]{40}|(?<![A-Za-z0-9])sk-[A-Za-z0-9]{40}|' +
    'AKIA[0-9A-Z]{16}|AIza[\w-]{35}|xox[abprs]-[\w-]{20}|npm_[A-Za-z0-9]{36}|eyJ[\w-]{15,}\.eyJ[\w-]{15,}\.[\w-]{15}'))

# Everything there is to read: what it is called in the report, its name, and its bytes when they are needed.
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$things = foreach ($given in $Path) {
    $item = Get-Item -LiteralPath $given -Force
    $files = if ($item.PSIsContainer) { Get-ChildItem -LiteralPath $item.FullName -Recurse -File -Force } else { $item }
    $above = if ($item.PSIsContainer) { $item.FullName.TrimEnd('\').Length + 1 } else { $item.DirectoryName.TrimEnd('\').Length + 1 }
    foreach ($file in $files) {
        [pscustomobject]@{ Shown = $file.FullName.Substring($above); Name = $file.Name; File = $file.FullName; Entry = $null }
        if ($file.Extension -ne '.zip') { continue }
        $archive = [IO.Compression.ZipFile]::OpenRead($file.FullName)
        foreach ($entry in $archive.Entries | Where-Object Name) {
            [pscustomobject]@{ Shown = "$($file.Name)!$($entry.FullName)"; Name = $entry.Name; File = $file.FullName; Entry = $entry.FullName }
        }
        $archive.Dispose()
    }
}
foreach ($thing in $things) {
    $isCredit = [bool]($Attribution | Where-Object { $thing.Name -like $_ })
    $thing | Add-Member IsCredit $isCredit
}

$hits = New-Object Collections.Generic.List[object]
# The authors first: what they are called is known when the programs come.
foreach ($thing in @($things | Sort-Object { -not $_.IsCredit }, Shown)) {
    if ($thing.Entry) {
        $archive = [IO.Compression.ZipFile]::OpenRead($thing.File)
        $from = $archive.GetEntry($thing.Entry).Open()
        $memory = New-Object IO.MemoryStream
        $from.CopyTo($memory)
        $data = $memory.ToArray()
        $from.Dispose(); $archive.Dispose()
    }
    # Of an archive itself there is only its name. Its bytes are compressed, and what they hold comes one by one.
    elseif ($thing.File -like '*.zip') { $data = New-Object byte[] 0 }
    else { $data = [IO.File]::ReadAllBytes($thing.File) }
    $hits.AddRange($scanner.Scan($thing.Shown, $data, $thing.IsCredit))
    # A name can say something as well.
    $hits.AddRange($scanner.Scan("(name) $($thing.Shown)", [Text.Encoding]::UTF8.GetBytes($thing.Shown), $false))
}

$groups = @(if ($All) { $hits | ForEach-Object { , @($_) } } else { $hits | Group-Object Fails, Kind, File | ForEach-Object { , @($_.Group) } })
$groups | Sort-Object { -not $_[0].Fails }, { $_[0].Kind }, { $_[0].File }, { $_[0].Offset } | ForEach-Object {
    [pscustomobject]@{
        Result = if ($_[0].Fails) { 'FAILS' } else { 'listed' }
        Kind = $_[0].Kind; File = $_[0].File; Count = $_.Count; Offset = '0x{0:x}' -f $_[0].Offset; Excerpt = $_[0].Excerpt
    }
}
exit [int](@($hits | Where-Object Fails).Count -gt 0)
