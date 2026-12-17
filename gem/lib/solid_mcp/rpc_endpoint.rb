# frozen_string_literal: true

require "active_support/security_utils"
require "json"
require "solid_mcp/dispatcher"

module SolidMCP
  # POST {mount}/{operation} with the edge's bearer. Transport and envelope problems answer
  # with an HTTP status; Rails failing to run an operation answers 200 with outcome "fault".
  class RpcEndpoint
    MAX_REQUEST_BYTES = 8 * 1024 * 1024
    BEARER_PREFIX = "Bearer "

    # @param config [SolidMCP::Configuration]
    # @param dispatcher [#call] answers a decoded request with a reply Hash
    def initialize(config: SolidMCP.config, dispatcher: Dispatcher.new)
      @config = config
      @dispatcher = dispatcher
    end

    def call(env)
      Rails.application.executor.wrap { handle(env) }
    end

    # Shown by `bin/rails routes`: never the token.
    def inspect
      "#<#{self.class.name} config=#{@config.inspect}>"
    end

    private

    def handle(env)
      return error(405, "method_not_allowed") unless env["REQUEST_METHOD"] == "POST"
      return error(401, "unauthorized") unless authenticated?(env)

      operation = env["PATH_INFO"].to_s.split("/").last
      return error(404, "not_found") unless OPERATIONS.include?(operation)

      body = read_body(env)
      return error(413, "payload_too_large") unless body

      request = JSON.parse(body)
      return error(400, "invalid_request") unless request.is_a?(Hash) && request["version"] == RPC_VERSION
      # A captured body cannot be replayed against another operation
      return error(400, "operation_mismatch") unless request["operation"] == operation

      json(200, @dispatcher.call(request))
    rescue JSON::ParserError
      error(400, "malformed_json")
    rescue StandardError => e
      Rails.error.report(e, handled: true, severity: :error)
      error(500, "internal_error")
    end

    def authenticated?(env)
      token = @config.rpc_token.to_s
      header = env["HTTP_AUTHORIZATION"].to_s
      return false if token.empty? || !header.start_with?(BEARER_PREFIX)

      ActiveSupport::SecurityUtils.secure_compare(header.delete_prefix(BEARER_PREFIX), token)
    end

    def read_body(env)
      body = env["rack.input"]&.read(MAX_REQUEST_BYTES + 1).to_s
      body if body.bytesize <= MAX_REQUEST_BYTES
    end

    def json(status, payload)
      body = JSON.generate(payload)
      [ status, { "content-type" => "application/json", "content-length" => body.bytesize.to_s }, [ body ] ]
    end

    def error(status, code)
      json(status, { version: RPC_VERSION, error: code })
    end
  end
end
