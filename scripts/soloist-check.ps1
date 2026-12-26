# Checks what Spotify Soloist can do for Windence. Start Soloist first:
#   .\soloist.exe --device-name "Windence test" --ws 127.0.0.1:9090
# then pick "Windence test" in the Spotify app and run this script.
# The log holds track links, times and errors. It has no key and no account name.
param(
    [string]$Address = '127.0.0.1:9090',
    [string]$First = 'spotify:track:7d23MhPFE9eB3U8DPRirnL',
    [string]$Second = 'spotify:track:40tPP3K10yMZxwnT65REKj',
    [string]$Log = (Join-Path (Get-Location) 'soloist-check.log')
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
Set-Content -Path $Log -Value 'Soloist check' -Encoding UTF8

function Note([string]$line) {
    $stamped = '{0,8} ms  {1}' -f $clock.ElapsedMilliseconds, $line
    Write-Host $stamped
    Add-Content -Path $Log -Value $stamped -Encoding UTF8
}

function Result([string]$line) {
    $results.Add($line)
    Note "RESULT $line"
}

function Ask([string]$question) {
    $answer = Read-Host $question
    Result "$question $answer"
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

function Timed([string]$name, [long]$ms) {
    if ($ms -lt 0) { Result "${name}: FAILED, timed out" } else { Result "${name}: $ms ms" }
}

try {
    $null = $socket.ConnectAsync([Uri]"ws://$Address", $none).GetAwaiter().GetResult()
    Send 'get_auth_state'
    if ((WaitFor { $script:signedIn } 5000) -lt 0) {
        throw 'Soloist is not paired. Pick it in the Spotify app, then run this again.'
    }
    Send 'activate'
    Listen 2000

    Note '--- 1. Does a track play?'
    Send 'play' @{ uri = $First }
    Timed 'track start' (WaitFor { $script:item -eq $First -and $script:status -eq 'playing' } 20000)
    Listen 8000
    Ask 'Do you hear the first track? (y/n)'

    Note '--- 2. How does the next queued track start?'
    Send 'add_to_queue' @{ uri = $Second }
    Listen 2000
    Send 'get_queue' @{ limit = 3 }
    Listen 1000
    if ($script:item -eq $First -and $script:durationMs -gt 15000) {
        Send 'seek' @{ position_ms = $script:durationMs - 10000 }
        Timed 'queued track, after a seek to 10000 ms before the end' (WaitFor { $script:item -eq $Second -and $script:status -eq 'playing' } 25000)
        Listen 5000
        Ask 'Was there a gap between the two tracks? (none/short/long)'
    } else {
        Result 'queued track: SKIPPED, the first track is not active or has no length'
    }

    Note '--- 3. Can a voice line go between pause and play?'
    Send 'pause'
    Timed 'pause' (WaitFor { $script:status -eq 'paused' } 5000)
    try {
        Add-Type -AssemblyName System.Speech
        (New-Object Speech.Synthesis.SpeechSynthesizer).Speak('This is a test of the DJ voice.')
    } catch {
        Note "voice not available: $($_.Exception.Message)"
    }
    Send 'play'
    Timed 'resume' (WaitFor { $script:status -eq 'playing' } 5000)
    Listen 3000

    Note '--- 4. What follows the last track?'
    Send 'play' @{ uri = $Second }
    Listen 3000
    if ($script:item -eq $Second -and $script:status -eq 'playing' -and $script:durationMs -gt 15000) {
        Send 'seek' @{ position_ms = $script:durationMs - 8000 }
        $null = WaitFor { $script:item -ne $Second -or $script:status -in 'idle', 'paused' } 25000
        Listen 5000
        Result "after the last track: status=$($script:status) item=$($script:item) (last was $Second)"
    } else {
        Result 'after the last track: SKIPPED, the track did not start'
    }
    Send 'pause'
    Listen 1000
} catch {
    Result "stopped early: $($_.Exception.GetBaseException().Message)"
} finally {
    $socket.Dispose()
    Write-Host "`nSummary:"
    $results | ForEach-Object { Write-Host "  $_" }
    Write-Host "`nLog: $Log"
}
