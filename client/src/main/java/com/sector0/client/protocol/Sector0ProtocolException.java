package com.sector0.client.protocol;

/**
 * Typed validation error thrown when encoding or decoding {@code sector0:v1} frames fails.
 */
public final class Sector0ProtocolException extends Exception {
	public Sector0ProtocolException(String message) {
		super(message);
	}

	public Sector0ProtocolException(String message, Throwable cause) {
		super(message, cause);
	}
}
