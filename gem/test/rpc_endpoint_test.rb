# frozen_string_literal: true

require "test_helper"

class RpcEndpointTest < Minitest::Test
  TOKEN = "edge-secret"

  def setup
    config = SolidMCP::Configuration.new
    config.rpc_token = TOKEN
    @endpoint = Rack::MockRequest.new(SolidMCP::RpcEndpoint.new(config: config))
  end

  def post(path, body, token: TOKEN)
    headers = { "CONTENT_TYPE" => "application/json" }
    headers["HTTP_AUTHORIZATION"] = "Bearer #{token}" if token
    @endpoint.post(path, headers.merge(input: body.is_a?(String) ? body : JSON.generate(body)))
  end

  def describe_request(operation = "describe")
    { version: 1, operation: operation, request_id: "r-1" }
  end

  def test_the_edge_is_answered
    response = post("/describe", describe_request)

    assert_equal 200, response.status
    assert_equal "accepted", JSON.parse(response.body)["outcome"]
  end

  def test_without_the_edges_token_nothing_is_answered
    assert_equal 401, post("/describe", describe_request, token: nil).status
    assert_equal 401, post("/describe", describe_request, token: "guess").status
  end

  def test_an_unknown_operation_is_not_found
    assert_equal 404, post("/shutdown", describe_request).status
  end

  def test_a_body_cannot_be_replayed_against_another_operation
    assert_equal 400, post("/dispatch", describe_request).status
  end

  def test_malformed_or_foreign_envelopes_are_refused
    assert_equal 400, post("/describe", "{not json").status
    assert_equal 400, post("/describe", describe_request.merge(version: 2)).status
  end

  def test_only_post_is_answered
    assert_equal 405, @endpoint.get("/describe", "HTTP_AUTHORIZATION" => "Bearer #{TOKEN}").status
  end
end
