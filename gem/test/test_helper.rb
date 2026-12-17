# frozen_string_literal: true

ENV["RAILS_ENV"] = "test"
require_relative "dummy/config/environment"
require "minitest/autorun"
require "rack/mock"
require "solid_mcp/rpc_endpoint"

FIXTURES = File.expand_path("../../tests/fixtures", __dir__)

module RpcHelpers
  STATELESS_META = {
    "io.modelcontextprotocol/protocolVersion" => "2026-07-28",
    "io.modelcontextprotocol/clientCapabilities" => { "elicitation" => { "form" => {} } }
  }.freeze

  def rpc(operation, token: nil, **fields)
    credentials = { "headers" => token ? { "authorization" => "Bearer #{token}" } : {} }
    SolidMCP::Dispatcher.new.call(
      { "version" => 1, "operation" => operation, "request_id" => "r-1", "credentials" => credentials }
        .merge(fields.transform_keys(&:to_s))
    ).deep_stringify_keys
  end

  def call_tool(name, arguments = {}, token: nil, **params)
    message = { "jsonrpc" => "2.0", "id" => 1, "method" => "tools/call",
                "params" => { "name" => name, "arguments" => arguments, "_meta" => STATELESS_META }.merge(params) }
    rpc("dispatch", token: token, message: message)
  end
end
