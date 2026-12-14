<h1>Elden Ring Spell Wheel</h1>
Source code for the Spell Wheel mod, which allows you to quickly
switch spells without having to cycle through them one by one.

Nexus page: https://www.nexusmods.com/eldenring/mods/9636

<h2>Modded Spell Icons</h2>
<p>
In order to show icons of modded spells,
the user must specify a path to a directory.<br>
This path is relative to
<em>ELDEN RING/Game/mods/spellwheel/icons</em>.<br>
The directory must contain a path to mod/menu/hi, in which
must be <em>01_common.tpf.dcx</em> and <em>01_common.sblytbnd.dcx</em> files.<br>
These files are contain the compressed icon bytes and the icon atlas data respectively.
This method is supported by both Convergence and Reforged.
</p>

<h2>Slowdown</h2>
<p>
The game slows down while a wheel is open, and goes back to its previous speed once the wheel closes.<br>
It never slows down while Seamless Co-op is loaded, since that would desync the session.<br>
These are the settings for it in <em>spellwheel.toml</em>:
</p>
<ul>
<li><em>slowdown_enabled</em>: whether to slow the game down at all.</li>
<li><em>slowdown_factor</em>: the game speed while a wheel is open, from 0.01 to 1.0. Default is 0.25, a quarter of the normal speed.</li>
<li><em>item_slowdown_factor</em>: a different game speed for the item wheel. Not set by default.</li>
<li><em>slowdown_ease_time</em>: how many seconds it takes to slow down and to get back to normal.</li>
</ul>

<h2>Building</h2>
<p>
You need Rust and the MSVC build tools. The nightly version of Rust is pinned in <em>rust-toolchain.toml</em>,
because the <em>static-detour</em> feature of <em>retour</em> only compiles on nightly.<br>
Run <em>cargo build --release</em>, which creates <em>target/release/spellwheel.dll</em>.
</p>
