/** RFC 9457 problem response from the API, or a network failure (status 0). */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly retryAfter?: number,
  ) {
    super(message)
    this.name = 'ApiError'
  }

  get isConflict(): boolean {
    return this.status === 409
  }

  get isNetwork(): boolean {
    return this.status === 0
  }
}
