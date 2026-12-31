.PHONY: repeat darwin check gate review release install
check gate:
	python3 -B scripts/gate.py
repeat:
	python3 -B scripts/gate.py --repeat
darwin:
	python3 -B scripts/gate.py --darwin
review:
	python3 -B scripts/policy.py
release install:
	@echo "Activation blocked. Submit signed artifacts to Nonlinear through the release gate." >&2
	@exit 1
