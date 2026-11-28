$ErrorActionPreference = 'Stop'
$path = 'D:\claude-chatgpt\RustEngine-FNF\dist\Rust Engine FNF 0.7.0h - PC\mods\FallenOS\scripts\pause_substate.lua'
$content = [System.IO.File]::ReadAllText($path)

function Replace-RegexBlock([string]$pattern, [string]$replacement, [string]$label) {
    $script:content = [regex]::Replace(
        $script:content,
        $pattern,
        [System.Text.RegularExpressions.MatchEvaluator]{
            param($match)
            return $replacement
        },
        [System.Text.RegularExpressions.RegexOptions]::Singleline,
        [TimeSpan]::FromSeconds(2)
    )
    if ($script:content -notmatch [regex]::Escape($label)) {
        throw "Replacement failed: $label"
    }
}

$content = [regex]::Replace($content, '(?m)^-- Reflect is not automatically exposed inside runHaxeCode''s HScript interpreter\.\r?\nif addHaxeLibrary then pcall\(addHaxeLibrary, ''Reflect''\) end\r?\n\r?\n', '')
$content = [regex]::Replace(
    $content,
    'local function pauseStartMusic\(\).*?\r?\nend\r?\n\r?\nlocal function pauseStopMusic\(\).*?\r?\nend',
    @'
local function pauseStartMusic()
    -- Native Rust Engine keeps gameplay audio paused and starts the UI track.
    if runRustCode then pcall(runRustCode, "startPauseMusic()") end
end

local function pauseStopMusic()
    if runRustCode then pcall(runRustCode, "stopPauseMusic()") end
end
'@,
    [System.Text.RegularExpressions.RegexOptions]::Singleline
)
$content = [regex]::Replace(
    $content,
    'local function pauseChangeDifficulty\(index\).*?\r?\nend\r?\n\r?\nlocal function pauseOpenOptions\(\).*?\r?\nend',
    @'
local function pauseChangeDifficulty(index)
    if runRustCode then
        pcall(runRustCode, "changeDifficulty(" .. tostring(math.max(0, math.floor(index))) .. ")")
    end
end

local function pauseOpenOptions()
    closeCustomSubstate()
    if runRustCode then pcall(runRustCode, "openOptions()") end
end
'@,
    [System.Text.RegularExpressions.RegexOptions]::Singleline
)
$content = [regex]::Replace(
    $content,
    '            if runHaxeCode then\r?\n                pcall\(runHaxeCode, \[\[.*?\]\]\)\r?\n            end\r?\n            closeCustomSubstate\(\)',
    @'
            if runRustCode then
                pcall(runRustCode, "seekSong(" .. tostring(math.max(0, pauseSkipTime)) .. ", true)")
            end
            closeCustomSubstate()
'@,
    [System.Text.RegularExpressions.RegexOptions]::Singleline
)
$content = [regex]::Replace(
    $content,
    'local function pauseSetWindowTitle\(mode\).*?\r?\nend',
    @'
local function pauseSetWindowTitle(mode)
    -- Native window backend does not currently expose a runtime title setter.
end
'@,
    [System.Text.RegularExpressions.RegexOptions]::Singleline
)
if ($content -match 'runHaxeCode|addHaxeLibrary') {
    throw 'Some Haxe calls remain in pause_substate.lua'
}
[System.IO.File]::WriteAllText($path, $content, [System.Text.UTF8Encoding]::new($false))
'pause_substate.lua converted'
