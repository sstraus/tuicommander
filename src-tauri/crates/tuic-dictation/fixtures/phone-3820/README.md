# Italian phone utterance

`computer-si.wav` is synthetic speech from the macOS `Alice` voice, mono 16 kHz
16-bit, saying "Computer, sì.". No person was recorded. Regenerate it with:

```sh
say -v Alice -o computer-si.wav --file-format=WAVE --data-format=LEI16@16000 "Computer, sì."
```
