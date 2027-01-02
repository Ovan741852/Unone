# What is built never says where it was built: Rust writes the full path of every source file into the program, with the
# name of whoever built it, and a web game hands that program to everybody. Each build script adds these to RUSTFLAGS.
function Get-SourcePathFlags([Parameter(Mandatory=$true)][string]$Repo) {
    $cargo = if ($env:CARGO_HOME) { [IO.Path]::GetFullPath($env:CARGO_HOME) } else { Join-Path $HOME '.cargo' }
    # The last one that fits wins: the narrow ones stand behind the wide one.
    foreach ($pair in @(@($HOME, 'home'), @($cargo, 'cargo'), @([IO.Path]::GetFullPath($Repo), 'unone'))) {
        $from = $pair[0].TrimEnd('\', '/')
        if ($from -match '\s') { Write-Warning "The program will say where it was built: RUSTFLAGS cannot hold a path with a space ($from)."; continue }
        " --remap-path-prefix=$from=$($pair[1])"
    }
}
