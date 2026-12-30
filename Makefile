.PHONY: check gate review release install
check gate:
	python3 -B scripts/gate.py
review:
	python3 -B scripts/policy.py
release install:
	@echo "Activation blocked. Submit signed artifacts to Nonlinear through the release gate." >&2
	@exit 1
