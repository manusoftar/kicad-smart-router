"""Explicit error types. Nothing is ever reported as success when one of these applies."""


class PcbOptimizerError(Exception):
    """Base class."""


class EngineNotFound(PcbOptimizerError):
    """The sidecar executable could not be located."""


class ProtocolMismatch(PcbOptimizerError):
    """Host and engine disagree on protocol or schema version."""


class InvalidDesignError(PcbOptimizerError):
    """The engine rejected the design as inconsistent."""


class BadRequestError(PcbOptimizerError):
    """The engine could not understand the request (a bug in the host)."""


class Cancelled(PcbOptimizerError):
    """The run was cancelled."""


class EngineTimeout(PcbOptimizerError):
    """The engine did not finish within the wall-clock timeout and was killed."""


class EngineCrashed(PcbOptimizerError):
    """The engine exited without delivering a result or error event."""
