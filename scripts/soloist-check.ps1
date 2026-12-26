# Checks whether Windence could play through Spotify Soloist, one track at a
# time. Start Soloist first:
#   .\soloist.exe --device-name "Windence test" --ws 127.0.0.1:9090
# then pick "Windence test" in the Spotify app and run this script.
#
#   .\soloist-check.ps1             about two minutes, no questions
#   .\soloist-check.ps1 -Ends 20    more track ends, about four minutes
#   .\soloist-check.ps1 -Watch 40   sends nothing, records for 40 minutes
#
# The files hold track and playlist links, times and errors. They have no key,
# account name or device name.
param(
    [string]$Address = '127.0.0.1:9090',
    [string]$First = 'spotify:track:7d23MhPFE9eB3U8DPRirnL',
    [string]$Second = 'spotify:track:40tPP3K10yMZxwnT65REKj',
    [int]$Ends = 6,
    [int]$Watch = 0,
    [string]$Log = (Join-Path (Get-Location) 'soloist-check.log'),
    [string]$Trace = (Join-Path (Get-Location) 'soloist-trace.jsonl')
)
$ErrorActionPreference = 'Stop'
$clock = [Diagnostics.Stopwatch]::StartNew()
$none = [Threading.CancellationToken]::None
$socket = New-Object Net.WebSockets.ClientWebSocket
$bytesIn = New-Object byte[] 65536
$buffer = New-Object 'ArraySegment[byte]' -ArgumentList @(, $bytesIn)
$script:receiving = $null
$script:text = New-Object IO.MemoryStream
$script:item = $null
$script:durationMs = 0
$script:status = 'unknown'
$script:signedIn = $false
$results = New-Object Collections.Generic.List[string]
$script:changes = 0
Set-Content -Path $Log -Value 'Soloist check 2' -Encoding UTF8
Set-Content -Path $Trace -Value '' -Encoding UTF8

function Note([string]$line) {
    $stamped = '{0,8} ms  {1}' -f $clock.ElapsedMilliseconds, $line
    Write-Host $stamped
    Add-Content -Path $Log -Value $stamped -Encoding UTF8
}

function Result([string]$line) {
    $results.Add($line)
    Note "RESULT $line"
}

function Send([string]$command, [hashtable]$fields = @{}) {
    $json = (@{ type = 'command'; command = $command } + $fields) | ConvertTo-Json -Compress
    Note "> $json"
    $bytes = [Text.Encoding]::UTF8.GetBytes($json)
    $part = New-Object 'ArraySegment[byte]' -ArgumentList @(, $bytes)
    $null = $socket.SendAsync($part, [Net.WebSockets.WebSocketMessageType]::Text, $true, $none).GetAwaiter().GetResult()
}

function Remember($entity) {
    $script:item = $entity.uri
    $length = $entity.decorations.playback.duration_ms
    if ($length) { $script:durationMs = [int]$length } else { $script:durationMs = 0 }
}

function Read-Message($message) {
    switch ($message.type) {
        'auth_state' {
            $script:signedIn = [bool]$message.logged_in
            Note "< auth_state logged_in=$($message.logged_in) is_active=$($message.is_active)"
        }
        'playback_state' {
            $script:status = $message.status
            if ($message.item.uri) { Remember $message.item }
            Note "< playback_state $($message.status) $($script:item) quality=$($message.audio_quality.tier) at=$($message.position.position_ms)"
        }
        'track_changed' {
            Remember $message.item
            Note "< track_changed $($script:item)"
        }
        'playback_changed' {
            $script:status = $message.status
            $script:changes++
            Note "< playback_changed $($message.status)"
        }
        'position_sync' { Note "< position_sync at=$($message.position.position_ms) speed=$($message.position.speed)" }
        'queue_changed' {
            $next = @($message.upcoming | Where-Object { $_ } | Select-Object -First 3 | ForEach-Object { "$($_.source):$($_.item.uri)" }) -join ' '
            Note "< queue_changed next: $next"
        }
        'error' { Note "< error $($message.message)" }
        default { Note "< $($message.type) $($message.command)" }
    }
}

# Reads one message, or returns nothing after the wait. A read still waiting is
# kept for the next call, because cancelling it would close the socket.
function Receive([int]$waitMs) {
    $until = $clock.ElapsedMilliseconds + $waitMs
    while ($true) {
        if (-not $script:receiving) { $script:receiving = $socket.ReceiveAsync($buffer, $none) }
        $left = [Math]::Max(0, $until - $clock.ElapsedMilliseconds)
        if (-not $script:receiving.Wait([int]$left)) { return }
        $got = $script:receiving.Result
        $script:receiving = $null
        if ($got.MessageType -eq 'Close') { throw 'Soloist closed the connection' }
        $script:text.Write($bytesIn, 0, $got.Count)
        if (-not $got.EndOfMessage) { continue }
        $json = [Text.Encoding]::UTF8.GetString($script:text.ToArray())
        $script:text.SetLength(0)
        $clean = $json -replace '"device_name"\s*:\s*"[^"]*"', '"device_name":""'
        Add-Content -Path $Trace -Value ('{0} {1}' -f $clock.ElapsedMilliseconds, $clean) -Encoding UTF8
        Read-Message ($json | ConvertFrom-Json)
        return
    }
}

# Waits until the condition holds. Returns the milliseconds it took, or -1.
function WaitFor([scriptblock]$condition, [int]$timeoutMs) {
    $from = $clock.ElapsedMilliseconds
    while ($clock.ElapsedMilliseconds - $from -lt $timeoutMs) {
        if (& $condition) { return $clock.ElapsedMilliseconds - $from }
        Receive 250
    }
    return -1
}

function Listen([int]$ms) { $null = WaitFor { $false } $ms }

try {
    $null = $socket.ConnectAsync([Uri]"ws://$Address", $none).GetAwaiter().GetResult()
    Send 'get_auth_state'
    if ((WaitFor { $script:signedIn } 5000) -lt 0) {
        throw 'Soloist is not paired. Pick it in the Spotify app, then run this again.'
    }
    if ($Watch -gt 0) {
        Note "Recording for $Watch minutes. Use the Spotify app as you like."
        Listen ($Watch * 60000)
        Result "recorded $Watch minutes"
        return
    }

    Send 'activate'
    Send 'set_repeat_context' @{ enabled = $false }
    Send 'set_repeat_track' @{ enabled = $false }
    Send 'set_shuffle' @{ enabled = $false }
    Listen 2000

    # Starts one track the way Windence would and waits until it plays.
    function Play-One([string]$uri) {
        $script:status = 'waiting'
        Send 'play' @{ uri = $uri }
        return WaitFor { $script:item -eq $uri -and $script:status -eq 'playing' } 20000
    }

    Note "--- 1. $Ends track ends"
    for ($n = 1; $n -le $Ends; $n++) {
        if ($n % 2) { $uri = $First } else { $uri = $Second }
        $ms = Play-One $uri
        if ($ms -lt 0 -or $script:durationMs -lt 15000) { Result "end ${n}: SKIPPED, the track did not start"; continue }
        Listen 1500
        $script:status = 'waiting'
        Send 'seek' @{ position_ms = $script:durationMs - 5000 }
        $null = WaitFor { $script:status -eq 'playing' } 5000
        $from = $clock.ElapsedMilliseconds
        $before = $script:changes
        $null = WaitFor { $script:changes -ne $before -or $script:item -ne $uri } 12000
        $ended = $clock.ElapsedMilliseconds - $from
        if ($n -eq 1) { Listen 4000 }
        $what = if ($script:item -ne $uri) { "another track: $($script:item)" } elseif ($n -eq 1 -and $script:status -eq 'playing') { 'the same track again' } else { "status $($script:status)" }
        Result "end ${n}: start took $ms ms, first sign of the end after $ended ms (about 5000 expected), then $what"
    }

    Note '--- 2. Quick skips'
    foreach ($n in 1..10) {
        if ($n % 2) { $uri = $First } else { $uri = $Second }
        Send 'play' @{ uri = $uri }
        Listen 400
    }
    Listen 5000
    Result "ten quick skips: ended on the right track: $($script:item -eq $Second), status $($script:status)"

    Note '--- 3. Does a queued track outlive a new play?'
    $null = Play-One $First
    Send 'add_to_queue' @{ uri = $Second }
    Listen 1500
    $null = Play-One $First
    Send 'get_queue' @{ limit = 3 }
    Listen 1500
    Send 'skip_next'
    Listen 3000
    $left = $script:item -eq $Second
    Result "queued track is still there after a new play: $left"
    Send 'pause'
    Listen 1000
} catch {
    Result "stopped early: $($_.Exception.GetBaseException().Message)"
} finally {
    $socket.Dispose()
    Write-Host "`nSummary:"
    $results | ForEach-Object { Write-Host "  $_" }
    Write-Host "`nFiles: $Log and $Trace"
}
