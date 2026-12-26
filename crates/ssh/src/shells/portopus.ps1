# Passed with -Command, after the profile. No double quotes and no comments below: it travels as one argument.
$Global:__hd = @{ mark = $env:PORTOPUS_MARK; prompt = $function:prompt; read = $function:PSConsoleHostReadLine; ran = $false }
Remove-Item Env:PORTOPUS_MARK -ErrorAction Ignore
function Global:__hd_osc($text) { [Console]::Write([char]27 + ']633;' + $Global:__hd.mark + ';' + $text + [char]7) }
function Global:prompt {
  $ok = $?
  $code = $Global:LASTEXITCODE
  if ($Global:__hd.ran) {
    $Global:__hd.ran = $false
    $result = if ($ok) { 0 } elseif ($code) { $code } else { 1 }
    __hd_osc ('D;' + $result)
  }
  $dir = $ExecutionContext.SessionState.Path.CurrentLocation
  if ($dir.Provider.Name -eq 'FileSystem') { __hd_osc ('cwd;' + $dir.ProviderPath) }
  __hd_osc 'A'
  if (-not $ok) { Write-Error 'x' -ErrorAction Ignore }
  $text = (& $Global:__hd.prompt) -join ''
  $Global:LASTEXITCODE = $code
  $text + [char]27 + ']633;' + $Global:__hd.mark + ';B' + [char]7
}
if ($Global:__hd.read) {
  function Global:PSConsoleHostReadLine {
    $line = & $Global:__hd.read
    if ($line -and $line.Trim()) {
      $Global:__hd.ran = $true
      __hd_osc ('C;' + ($line.Replace('\', '\\').Replace([string][char]10, '\n') -replace '[\x00-\x1f\x7f]', ''))
    }
    $line
  }
}
