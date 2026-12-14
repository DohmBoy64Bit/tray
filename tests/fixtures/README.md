# Regression fixtures

`Demo Disc.iso`, `Demo Disc.bin`, and `Demo Disc.cue` are a tiny synthetic ISO 9660
volume and its raw MODE1/2352 wrapper. They contain no third-party data and are
used by the unit tests for container detection, probing, and sector conversion.

Regenerate them with:

```powershell
python -I scripts/make_demo_disc.py tests/fixtures
```
