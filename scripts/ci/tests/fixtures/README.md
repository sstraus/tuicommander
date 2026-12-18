# Recorded API schema

`candidate-run.json` and `candidate-artifacts.json` were recorded on 2026-12-11
from the public repository's Actions REST API, run `48700620087`.
The run fixture retains only fields used to check provenance. Artifact metadata
is the original response. It contains no archive contents or credentials.

The fixture's failed overall run is intentional: one successful job can supply
pass evidence even when a sibling job fails. Production uploads pass evidence
only after all steps of that job succeed. The unit test creates archive bytes
for our own format separately; it does not invent an external artifact format.
