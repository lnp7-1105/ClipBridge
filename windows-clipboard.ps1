# Synthetic pilot only. This process never prints arbitrary clipboard text.
$ErrorActionPreference = 'Stop'
try {
    $samples = @('CB-A', 'CB-B', 'CB-C')
    $command = [Console]::ReadLine()
    $current = Get-Clipboard -Raw -Format Text
    if ($current -isnot [string] -or -not $samples.Contains($current)) { exit 2 }
    if ($command -ceq 'read') {
        [Console]::Write($current)
        exit 0
    }
    $pair = $command.Split(' ')
    if ($pair.Count -ne 3 -or -not $current.Equals($pair[0]) -or -not $samples.Contains($pair[1])) { exit 3 }
    $deadline = [long]$pair[2]
    if ($deadline -ne 0 -and [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() -ge $deadline) { exit 5 }
    Set-Clipboard -Value $pair[1]
} catch {
    exit 4
}
