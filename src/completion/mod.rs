pub fn generate_completion(shell: &str) -> String {
    match shell.to_lowercase().as_str() {
        "bash" => generate_bash(),
        "zsh" => generate_zsh(),
        "fish" => generate_fish(),
        _ => String::from("# Unknown shell. Supported: bash, zsh, fish"),
    }
}

fn generate_bash() -> String {
    r#"_omnifetch_completions() {
    local cur prev opts
    COMPREPLY=()
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"

    opts="-h --help -V --version -l --logo --logo-mini --logo-top --border --border-title --nerd --nerd-only -j --json --export --no-color --privacy --no-privacy -T --timing --no-cache -t --theme --list-themes --gradient --completion -f --fast -a --all -p --preset --list-presets -m --modules --exclude --list-modules --network --git --quotes-file -i --image --image-cols --image-rows --image-protocol -c --config --check-config --gen-config --gen-config-force --show-errors --key-language"

    case "$prev" in
        -t|--theme)
            COMPREPLY=( $(compgen -W "catppuccin tokyo-night nord gruvbox dracula rose-pine" -- "$cur") )
            return 0
            ;;
        --gradient)
            COMPREPLY=( $(compgen -W "rainbow sunset cyberpunk synthwave fire ice matrix dracula" -- "$cur") )
            return 0
            ;;
        -p|--preset)
            COMPREPLY=( $(compgen -W "minimal pfetch nitch paleofetch compact hardware catnap macchina sysprint neofetch modern fastfetch detailed all" -- "$cur") )
            return 0
            ;;
        --completion)
            COMPREPLY=( $(compgen -W "bash zsh fish" -- "$cur") )
            return 0
            ;;
        --border-title)
            COMPREPLY=( $(compgen -W "left center right" -- "$cur") )
            return 0
            ;;
        --export)
            COMPREPLY=( $(compgen -W "svg html" -- "$cur") )
            return 0
            ;;
        -i|--image)
            COMPREPLY=( $(compgen -f -- "$cur") )
            return 0
            ;;
        --image-protocol)
            COMPREPLY=( $(compgen -W "auto kitty iterm2 none" -- "$cur") )
            return 0
            ;;
        --key-language)
            COMPREPLY=( $(compgen -W "en ru auto" -- "$cur") )
            return 0
            ;;
    esac

    if [[ "$cur" == -* ]]; then
        COMPREPLY=( $(compgen -W "$opts" -- "$cur") )
        return 0
    fi
}
complete -F _omnifetch_completions omnifetch
"#.to_string()
}

fn generate_zsh() -> String {
    r#"#compdef omnifetch

_omnifetch() {
    local -a opts
    opts=(
        '(-h --help)'{-h,--help}'[Print help]'
        '(-V --version)'{-V,--version}'[Print version]'
        '(-l --logo)'{-l,--logo}'[Logo kind]:logo:(auto none mini)'
        '--logo-mini[Use mini logo]'
        '--logo-top[Render logo on top]'
        '(-i --image)'{-i,--image}'[Image logo]:image file:_files'
        '--image-cols[Image width in cells]:cols:'
        '--image-rows[Image height in cells]:rows:'
        '--image-protocol[Image protocol]:protocol:(auto kitty iterm2 none)'
        '--border[Unicode box border]'
        '--border-title[Align border title]:align:(left center right)'
        '--nerd[Nerd Font icons]'
        '--nerd-only[Nerd Font icons only]'
        '--key-language[Key label language]:language:(en ru auto)'
        '(-j --json)'{-j,--json}'[JSON output]'
        '--export[Export to SVG or HTML]:format:(svg html)'
        '--no-color[Disable colors]'
        '--privacy[Mask user/host, IPs, serials and home paths]'
        '--no-privacy[Override privacy from config]'
        '(-T --timing)'{-T,--timing}'[Print timings]'
        '--no-cache[Bypass /dev/shm cache]'
        '--show-errors[Explain empty or skipped modules on stderr]'
        '(-t --theme)'{-t,--theme}'[Theme]:theme:(catppuccin tokyo-night nord gruvbox dracula rose-pine)'
        '--list-themes[List themes]'
        '--gradient[Gradient logo]:gradient:(rainbow sunset cyberpunk synthwave fire ice matrix dracula)'
        '--completion[Generate shell completions]:shell:(bash zsh fish)'
        '(-f --fast)'{-f,--fast}'[Minimal module set]'
        '(-a --all)'{-a,--all}'[All modules]'
        '(-p --preset)'{-p,--preset}'[Preset layout]:preset:(minimal pfetch nitch paleofetch compact hardware catnap macchina sysprint neofetch modern fastfetch detailed all)'
        '--list-presets[List presets]'
        '(-m --modules)'{-m,--modules}'[Comma-separated module IDs]'
        '--exclude[Skip selected modules]:module IDs:'
        '--list-modules[List all module IDs]'
        '--network[Enable network modules]'
        '--git[Git status]'
        '(-c --config)'{-c,--config}'[Config path]:file:_files'
        '--check-config[Validate configuration without collecting data]'
        '--gen-config[Interactive config wizard]:file:_files'
    )
    _arguments -s $opts
}

_omnifetch "$@"
"#.to_string()
}

fn generate_fish() -> String {
    r#"complete -c omnifetch -s h -l help -d 'Print help'
complete -c omnifetch -s V -l version -d 'Print version'
complete -c omnifetch -s l -l logo -d 'Logo kind' -a 'auto none mini'
complete -c omnifetch -l logo-mini -d 'Mini ASCII logo'
complete -c omnifetch -l logo-top -d 'Render logo on top'
complete -c omnifetch -s i -l image -r -d 'Image logo'
complete -c omnifetch -l image-cols -r -d 'Image width in cells'
complete -c omnifetch -l image-rows -r -d 'Image height in cells'
complete -c omnifetch -l image-protocol -a 'auto kitty iterm2 none' -d 'Image protocol'
complete -c omnifetch -l border -d 'Wrap in unicode border'
complete -c omnifetch -l border-title -a 'left center right' -d 'Border title alignment'
complete -c omnifetch -l nerd -d 'Prefix with Nerd Font icons'
complete -c omnifetch -l nerd-only -d 'Show only icons'
complete -c omnifetch -l key-language -a 'en ru auto' -d 'Key label language'
complete -c omnifetch -s j -l json -d 'Raw JSON output'
complete -c omnifetch -l export -a 'svg html' -d 'Export to SVG or HTML'
complete -c omnifetch -l no-color -d 'Disable colors'
complete -c omnifetch -l privacy -d 'Mask user/host, IPs, serials and home paths'
complete -c omnifetch -l no-privacy -d 'Override privacy from config'
complete -c omnifetch -s T -l timing -d 'Print timings'
complete -c omnifetch -l no-cache -d 'Disable /dev/shm cache'
complete -c omnifetch -l show-errors -d 'Explain empty or skipped modules'
complete -c omnifetch -s t -l theme -a 'catppuccin tokyo-night nord gruvbox dracula rose-pine' -d 'Color theme'
complete -c omnifetch -l list-themes -d 'List themes'
complete -c omnifetch -l gradient -a 'rainbow sunset cyberpunk synthwave fire ice matrix dracula' -d 'Logo gradient'
complete -c omnifetch -l completion -a 'bash zsh fish' -d 'Shell completions'
complete -c omnifetch -s f -l fast -d 'Minimal module set'
complete -c omnifetch -s a -l all -d 'All modules'
complete -c omnifetch -s p -l preset -a 'minimal pfetch nitch paleofetch compact hardware catnap macchina sysprint neofetch modern fastfetch detailed all' -d 'Layout preset'
complete -c omnifetch -l list-presets -d 'List presets'
complete -c omnifetch -s m -l modules -d 'Module IDs'
complete -c omnifetch -l exclude -r -f -d 'Skip selected module IDs'
complete -c omnifetch -l list-modules -d 'List modules'
complete -c omnifetch -l network -d 'Enable network modules'
complete -c omnifetch -l git -d 'Git stats'
complete -c omnifetch -s c -l config -r -d 'Config file'
complete -c omnifetch -l check-config -d 'Validate configuration without collecting data'
complete -c omnifetch -l gen-config -d 'Interactive config wizard'
"#.to_string()
}
