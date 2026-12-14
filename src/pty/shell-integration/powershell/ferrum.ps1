if ($env:FERRUM_SHELL_INTEGRATION -ne "1") { return }

function prompt {
    # Emit OSC 7 with current directory (forward slashes for URI).
    # [char]27 instead of `e: Windows PowerShell 5.1 does not know the `e escape.
    $esc = [char]27
    $path = $PWD.Path -replace '\\', '/'
    $host_name = [System.Net.Dns]::GetHostName()
    [Console]::Write("$esc]7;file://$host_name/$path$esc\")
    # Standard PS prompt
    "PS $($PWD.Path)> "
}
