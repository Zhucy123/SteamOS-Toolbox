# Toolbox UI SC

The bundled regular UI font is a renamed static subset of [Noto Sans SC](https://github.com/google/fonts/tree/main/ofl/notosanssc), copyright 2014–2021 Adobe, under the SIL Open Font License 1.1. It contains the project’s interface glyphs, not the whole Chinese character repertoire. The original license is in `licenses/OFL-Toolbox-UI-SC.txt`.

The upstream variable TTF's SHA-256 is `a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da`. To regenerate the subset from that file, run `python3 ci/subset-ui-font.py /path/to/NotoSansSC-wght.ttf` using fontTools with its optional HarfBuzz-free default subsetter.
